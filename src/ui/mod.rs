//! Ventana de Realce: pestañas Mejorar (con vista previa antes/después), Interpolar, Exportar y Cola.

mod compare;

use crate::engine::{list_models, models_dir, Model, ModelEntry};
use crate::pipeline::{self, Job, JobKind, VideoInfo};
use crate::queue::{Queue, Status};
use crate::settings::{
    config_dir, factory_presets, load_presets_from, save_presets_to, Codec, EnhanceSettings, ExportSettings,
    InterpSettings, Preset, ScaleMode, RIFE_MODELS, target_size, too_heavy_for_playback,
};
use adw::prelude::*;
use compare::Compare;
use gtk::{gio, glib};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const CSS: &str = "
progressbar.realce trough { min-height: 8px; border-radius: 99px; }
progressbar.realce progress { min-height: 8px; border-radius: 99px;
    background-image: linear-gradient(90deg, #e0245e, #ff6b9d); }
.realce-temp { font-weight: 700; font-feature-settings: \"tnum\"; }
.realce-preview { border-radius: 14px; }
";
const SCALES: [(&str, Option<f32>); 6] = [("Mismo tamaño (solo mejorar)", None), ("1,5×", Some(1.5)), ("2×", Some(2.0)),
    ("3×", Some(3.0)), ("4×", Some(4.0)), ("Tamaño exacto", Some(0.0))];
const PRESETS: [&str; 7] = ["ultrafast", "superfast", "veryfast", "faster", "medium", "slow", "veryslow"];

type Setter = Rc<dyn Fn()>;

struct App {
    window: adw::ApplicationWindow,
    toasts: adw::ToastOverlay,
    queue: Queue,
    video: RefCell<Option<(PathBuf, VideoInfo)>>,
    enhance: RefCell<EnhanceSettings>,
    interp: RefCell<InterpSettings>,
    export: RefCell<ExportSettings>,
    models: Vec<ModelEntry>,
    cache: Arc<Mutex<HashMap<String, Arc<Model>>>>,
    compare: Compare,
    time: gtk::Scale,
    video_title: adw::WindowTitle,
    action_buttons: Vec<gtk::Button>,
    refreshers: RefCell<Vec<Setter>>,
    debounce: RefCell<Option<glib::SourceId>>,
    preview_running: Cell<bool>,
    preview_pending: Cell<bool>,
    loading: Cell<bool>,
}

fn last_path() -> PathBuf {
    config_dir().join("ultimo.json")
}
fn user_presets_path() -> PathBuf {
    config_dir().join("presets.json")
}

pub fn build(app: &adw::Application, initial: Option<PathBuf>) {
    let provider = gtk::CssProvider::new();
    provider.load_from_string(CSS);
    gtk::style_context_add_provider_for_display(&gtk::gdk::Display::default().unwrap(), &provider,
                                                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    adw::StyleManager::default().set_color_scheme(adw::ColorScheme::PreferDark);

    let window = adw::ApplicationWindow::builder().application(app).title("Realce").default_width(1280)
        .default_height(820).build();
    let last = load_presets_from(&last_path()).into_iter().next();
    let compare = Compare::new();
    let time = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 1.0, 0.01);
    time.set_hexpand(true);
    time.set_draw_value(false);
    let state = Rc::new(App {
        window: window.clone(),
        toasts: adw::ToastOverlay::new(),
        queue: Queue::new(),
        video: RefCell::new(None),
        enhance: RefCell::new(last.as_ref().map(|p| p.enhance.clone()).unwrap_or_default()),
        interp: RefCell::new(last.as_ref().map(|p| p.interp.clone()).unwrap_or_default()),
        export: RefCell::new(last.as_ref().map(|p| p.export.clone()).unwrap_or_default()),
        models: list_models(),
        cache: Arc::new(Mutex::new(HashMap::new())),
        compare,
        time,
        video_title: adw::WindowTitle::new("Realce", "Abre un vídeo para empezar"),
        action_buttons: vec![
            gtk::Button::with_label("Mejorar"),
            gtk::Button::with_label("Interpolar"),
            gtk::Button::with_label("Mejorar + interpolar"),
        ],
        refreshers: RefCell::new(Vec::new()),
        debounce: RefCell::new(None),
        preview_running: Cell::new(false),
        preview_pending: Cell::new(false),
        loading: Cell::new(false),
    });

    let stack = adw::ViewStack::new();
    stack.add_titled_with_icon(&enhance_page(&state), Some("mejorar"), "Mejorar", "starred-symbolic");
    stack.add_titled_with_icon(&interp_page(&state), Some("interpolar"), "Interpolar", "media-playlist-repeat-symbolic");
    stack.add_titled_with_icon(&export_page(&state), Some("exportar"), "Exportar", "document-save-symbolic");
    let queue_widget = queue_page(&state);
    let queue_stack_page = stack.add_titled_with_icon(&queue_widget, Some("cola"), "Cola", "view-list-symbolic");

    let header = adw::HeaderBar::new();
    let switcher = adw::ViewSwitcher::builder().stack(&stack).policy(adw::ViewSwitcherPolicy::Wide).build();
    header.set_title_widget(Some(&switcher));
    let open = gtk::Button::builder().icon_name("document-open-symbolic").tooltip_text("Abrir vídeo").build();
    let st = state.clone();
    open.connect_clicked(move |_| choose_video(&st));
    header.pack_start(&open);
    header.pack_start(&presets_button(&state));
    let temp = gtk::Label::new(None);
    temp.add_css_class("realce-temp");
    header.pack_end(&temp);

    // barra inferior: qué vídeo y los botones para añadir a la cola
    let bottom = gtk::Box::builder().spacing(10).margin_top(8).margin_bottom(8).margin_start(12).margin_end(12).build();
    bottom.append(&state.video_title);
    state.video_title.set_hexpand(true);
    state.video_title.set_halign(gtk::Align::Start);
    for (i, button) in state.action_buttons.iter().enumerate() {
        button.add_css_class("pill");
        if i == 2 {
            button.add_css_class("suggested-action");
        }
        button.set_sensitive(false);
        let st = state.clone();
        let stack2 = stack.clone();
        let kind = [JobKind::Enhance, JobKind::Interpolate, JobKind::Both][i];
        button.connect_clicked(move |_| {
            if add_job(&st, kind) {
                stack2.set_visible_child_name("cola");
            }
        });
        bottom.append(button);
    }

    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(&stack));
    view.add_bottom_bar(&bottom);
    state.toasts.set_child(Some(&view));
    window.set_content(Some(&state.toasts));

    // arrastrar un vídeo a la ventana
    let drop = gtk::DropTarget::new(gio::File::static_type(), gtk::gdk::DragAction::COPY);
    let st = state.clone();
    drop.connect_drop(move |_, value, _, _| {
        if let Ok(file) = value.get::<gio::File>() {
            if let Some(path) = file.path() {
                open_video(&st, &path);
                return true;
            }
        }
        false
    });
    window.add_controller(drop);

    // refresco periódico: cola y temperatura de la gráfica
    let st = state.clone();
    glib::timeout_add_local(Duration::from_millis(400), move || {
        tick_queue(&st, &queue_stack_page);
        update_temperature(&temp);
        glib::ControlFlow::Continue
    });
    fn tick_queue(st: &Rc<App>, page: &adw::ViewStackPage) {
        let items = st.queue.snapshot();
        let running = items.iter().filter(|i| i.status == Status::Running).count();
        let waiting = items.iter().filter(|i| i.status == Status::Waiting).count();
        page.set_badge_number((running + waiting) as u32);
        page.set_needs_attention(running + waiting > 0);
        QUEUE_UPDATE.with(|f| if let Some(f) = f.borrow().as_ref() { f(&items) });
    }

    let st = state.clone();
    window.connect_close_request(move |w| on_close(&st, w));
    refresh_widgets(&state);
    if let Some(path) = initial {
        open_video(&state, &path);
        // REALCE_ENCOLAR=mejorar|interpolar|ambos: encola al abrir (para pruebas y para usarlo desde la terminal)
        let kind = match std::env::var("REALCE_ENCOLAR").as_deref() {
            Ok("mejorar") => Some(JobKind::Enhance),
            Ok("interpolar") => Some(JobKind::Interpolate),
            Ok("ambos") => Some(JobKind::Both),
            _ => None,
        };
        if let Some(kind) = kind {
            if add_job(&state, kind) {
                stack.set_visible_child_name("cola");
            }
        }
    }
    window.present();
}

thread_local! {
    static QUEUE_UPDATE: RefCell<Option<Box<dyn Fn(&[crate::queue::Item])>>> = RefCell::new(None);
}

fn toast(st: &App, text: &str) {
    st.toasts.add_toast(adw::Toast::builder().title(text).timeout(5).build());
}

fn refresh_widgets(st: &Rc<App>) {
    st.loading.set(true);
    for f in st.refreshers.borrow().iter() {
        f();
    }
    st.loading.set(false);
}

fn changed(st: &Rc<App>) {
    if !st.loading.get() {
        schedule_preview(st);
    }
}

// ---------------------------------------------------------------- vídeo y vista previa
fn choose_video(st: &Rc<App>) {
    let filter = gtk::FileFilter::new();
    filter.add_mime_type("video/*");
    filter.set_name(Some("Vídeos"));
    let filters = gio::ListStore::new::<gtk::FileFilter>();
    filters.append(&filter);
    let dialog = gtk::FileDialog::builder().title("Elegir vídeo").filters(&filters).modal(true).build();
    let st = st.clone();
    dialog.open(Some(&st.window.clone()), gio::Cancellable::NONE, move |res| {
        if let Ok(file) = res {
            if let Some(path) = file.path() {
                open_video(&st, &path);
            }
        }
    });
}

fn open_video(st: &Rc<App>, path: &Path) {
    match pipeline::probe(path) {
        Ok(info) => {
            st.video_title.set_title(&path.file_name().unwrap_or_default().to_string_lossy());
            st.video_title.set_subtitle(&format!("{}×{} · {:.2} fps · {:.1} s{}", info.width, info.height, info.fps,
                                                 info.duration, if info.has_audio { " · con audio" } else { "" }));
            st.time.set_range(0.0, (info.duration - 0.05).max(0.01));
            st.time.set_value(info.duration * 0.3);
            *st.video.borrow_mut() = Some((path.to_path_buf(), info));
            for b in &st.action_buttons {
                b.set_sensitive(true);
            }
            schedule_preview(st);
        }
        Err(e) => toast(st, &e),
    }
}

fn schedule_preview(st: &Rc<App>) {
    if let Some(id) = st.debounce.borrow_mut().take() {
        id.remove();
    }
    let st2 = st.clone();
    let id = glib::timeout_add_local_once(Duration::from_millis(350), move || {
        st2.debounce.borrow_mut().take();
        run_preview(&st2);
    });
    *st.debounce.borrow_mut() = Some(id);
}

fn run_preview(st: &Rc<App>) {
    let Some((path, _)) = st.video.borrow().clone() else { return };
    if st.preview_running.get() {
        st.preview_pending.set(true);
        return;
    }
    st.preview_running.set(true);
    st.compare.set_busy(true);
    let settings = st.enhance.borrow().clone();
    let t = st.time.value();
    let cache = st.cache.clone();
    let st2 = st.clone();
    glib::spawn_future_local(async move {
        let result = gio::spawn_blocking(move || {
            let model = match &settings.model {
                Some(id) => {
                    let mut c = cache.lock().unwrap();
                    match c.get(id) {
                        Some(m) => Some(m.clone()),
                        None => {
                            let m = Arc::new(Model::load(&models_dir().join(id), true)?);
                            c.insert(id.clone(), m.clone());
                            Some(m)
                        }
                    }
                }
                None => None,
            };
            pipeline::preview(&path, t, &settings, model.as_deref())
        }).await;
        match result {
            Ok(Ok(p)) => st2.compare.set_images(&p.before, &p.after, p.width, p.height),
            Ok(Err(e)) => st2.compare.set_message(&e),
            Err(_) => st2.compare.set_message("La vista previa falló"),
        }
        st2.preview_running.set(false);
        if st2.preview_pending.replace(false) {
            run_preview(&st2);
        }
    });
}

// ---------------------------------------------------------------- controles reutilizables
fn spin(st: &Rc<App>, title: &str, subtitle: &str, range: (f64, f64, f64), digits: u32,
        get: fn(&EnhanceSettings) -> f32, set: fn(&mut EnhanceSettings, f32)) -> adw::SpinRow {
    let row = adw::SpinRow::with_range(range.0, range.1, range.2);
    row.set_title(title);
    row.set_subtitle(subtitle);
    row.set_digits(digits);
    let (st2, r2) = (st.clone(), row.clone());
    st.refreshers.borrow_mut().push(Rc::new(move || r2.set_value(get(&st2.enhance.borrow()) as f64)));
    let st2 = st.clone();
    row.adjustment().connect_value_changed(move |adj| {
        if !st2.loading.get() {
            set(&mut st2.enhance.borrow_mut(), adj.value() as f32);
            changed(&st2);
        }
    });
    row
}

fn combo(items: &[&str]) -> adw::ComboRow {
    let row = adw::ComboRow::new();
    row.set_model(Some(&gtk::StringList::new(items)));
    row
}

// ---------------------------------------------------------------- pestaña Mejorar
fn enhance_page(st: &Rc<App>) -> gtk::Widget {
    // vista previa a la izquierda (se estira) y ajustes a la derecha con ancho fijo (legibles)
    let paned = gtk::Box::new(gtk::Orientation::Horizontal, 0);

    // izquierda: vista previa
    let left = gtk::Box::new(gtk::Orientation::Vertical, 8);
    left.set_margin_top(12);
    left.set_margin_bottom(8);
    left.set_margin_start(12);
    left.set_hexpand(true);
    let frame = gtk::Frame::new(None);
    frame.add_css_class("realce-preview");
    frame.set_child(Some(&st.compare.area));
    left.append(&frame);
    let controls = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    controls.append(&gtk::Label::new(Some("Momento del vídeo")));
    controls.append(&st.time);
    let zoom = gtk::Button::with_label("100 %");
    zoom.set_tooltip_text(Some("Ver a tamaño real / ajustar a la ventana"));
    let cmp = st.compare.clone();
    zoom.connect_clicked(move |b| b.set_label(if cmp.toggle_actual_size() { "Ajustar" } else { "100 %" }));
    controls.append(&zoom);
    left.append(&controls);
    let st2 = st.clone();
    st.time.connect_value_changed(move |_| schedule_preview(&st2));
    paned.append(&left);

    // derecha: ajustes
    let page = adw::PreferencesPage::new();
    let ai = adw::PreferencesGroup::builder().title("Inteligencia artificial").build();
    let mut names = vec!["Sin IA (solo filtros)".to_string()];
    names.extend(st.models.iter().map(|m| m.name.clone()));
    let refs: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
    let model_row = combo(&refs);
    model_row.set_title("Modelo");
    model_row.set_enable_search(true);
    let ids: Vec<Option<String>> = std::iter::once(None).chain(st.models.iter().map(|m| Some(m.id.clone()))).collect();
    let descriptions: Vec<String> = std::iter::once("No usa IA: solo aplica los filtros de abajo".to_string())
        .chain(st.models.iter().map(|m| {
            if m.license.contains("no comercial") { format!("{} · uso no comercial", m.description) } else { m.description.clone() }
        })).collect();
    {
        let (st2, r2, ids2, desc2) = (st.clone(), model_row.clone(), ids.clone(), descriptions.clone());
        st.refreshers.borrow_mut().push(Rc::new(move || {
            let idx = ids2.iter().position(|i| *i == st2.enhance.borrow().model).unwrap_or(0);
            r2.set_selected(idx as u32);
            r2.set_subtitle(&desc2[idx]);
        }));
    }
    let st2 = st.clone();
    model_row.connect_selected_notify(move |r| {
        let idx = r.selected() as usize;
        r.set_subtitle(&descriptions[idx.min(descriptions.len() - 1)]);
        if !st2.loading.get() {
            st2.enhance.borrow_mut().model = ids.get(idx).cloned().flatten();
            changed(&st2);
        }
    });
    ai.add(&model_row);

    let scale_names: Vec<&str> = SCALES.iter().map(|s| s.0).collect();
    let scale_row = combo(&scale_names);
    scale_row.set_title("Tamaño final");
    let width = adw::SpinRow::with_range(16.0, 7680.0, 2.0);
    width.set_title("Ancho");
    let height = adw::SpinRow::with_range(16.0, 4320.0, 2.0);
    height.set_title("Alto");
    {
        let (st2, sr, w2, h2) = (st.clone(), scale_row.clone(), width.clone(), height.clone());
        st.refreshers.borrow_mut().push(Rc::new(move || {
            let s = st2.enhance.borrow().scale;
            let idx = match s {
                ScaleMode::Keep => 0,
                ScaleMode::Factor(f) => SCALES.iter().position(|x| x.1 == Some(f)).unwrap_or(2),
                ScaleMode::Fixed(w, h) => {
                    w2.set_value(w as f64);
                    h2.set_value(h as f64);
                    5
                }
            };
            sr.set_selected(idx as u32);
            w2.set_visible(idx == 5);
            h2.set_visible(idx == 5);
        }));
    }
    let apply_scale = {
        let (st2, sr, w2, h2) = (st.clone(), scale_row.clone(), width.clone(), height.clone());
        Rc::new(move || {
            let idx = sr.selected() as usize;
            w2.set_visible(idx == 5);
            h2.set_visible(idx == 5);
            if st2.loading.get() {
                return;
            }
            st2.enhance.borrow_mut().scale = match SCALES[idx].1 {
                None => ScaleMode::Keep,
                Some(0.0) => ScaleMode::Fixed(w2.value() as u32, h2.value() as u32),
                Some(f) => ScaleMode::Factor(f),
            };
            changed(&st2);
        })
    };
    let a = apply_scale.clone();
    scale_row.connect_selected_notify(move |_| a());
    let a = apply_scale.clone();
    width.adjustment().connect_value_changed(move |_| a());
    let a = apply_scale.clone();
    height.adjustment().connect_value_changed(move |_| a());
    for r in [scale_row.upcast_ref::<gtk::Widget>(), width.upcast_ref(), height.upcast_ref()] {
        ai.add(r);
    }
    page.add(&ai);

    let clean = adw::PreferencesGroup::builder().title("Limpieza").description("Antes de la IA").build();
    clean.add(&spin(st, "Reducir ruido", "Grano y ruido de la imagen (0 = nada)", (0.0, 10.0, 0.1), 1,
                    |s| s.denoise, |s, v| s.denoise = v));
    clean.add(&spin(st, "Arreglar compresión", "Bloques y artefactos de vídeos muy comprimidos", (0.0, 10.0, 0.1), 1,
                    |s| s.deblock, |s, v| s.deblock = v));
    clean.add(&spin(st, "Quitar halos", "Bordes blancos alrededor de las líneas (vídeos sobre-afilados)", (0.0, 1.0, 0.05),
                    2, |s| s.dehalo, |s, v| s.dehalo = v));
    page.add(&clean);

    let detail = adw::PreferencesGroup::builder().title("Detalle").description("Después de la IA").build();
    detail.add(&spin(st, "Recuperar detalle", "Realza textura y detalle fino sin afilar los bordes (0,2–0,5)",
                     (0.0, 1.0, 0.05), 2, |s| s.detail, |s, v| s.detail = v));
    detail.add(&spin(st, "Mezclar original", "Devuelve algo del original para que la IA no quede «plástica» (0,1–0,3)",
                     (0.0, 1.0, 0.05), 2, |s| s.recover_original, |s, v| s.recover_original = v));
    detail.add(&spin(st, "Nitidez", "Afilar bordes (0 = nada; 0,3–0,8 suele bastar)", (0.0, 3.0, 0.05), 2,
                     |s| s.sharpen, |s, v| s.sharpen = v));
    detail.add(&spin(st, "Quitar bandas", "Escalones en degradados (cielos, fondos lisos)", (0.0, 1.0, 0.05), 2,
                     |s| s.deband, |s, v| s.deband = v));
    detail.add(&spin(st, "Grano", "Añade grano fino (look de película)", (0.0, 20.0, 0.5), 1,
                     |s| s.grain, |s, v| s.grain = v));
    page.add(&detail);

    let color = adw::PreferencesGroup::builder().title("Color").build();
    color.add(&spin(st, "Brillo", "0 = sin cambio", (-0.3, 0.3, 0.01), 2, |s| s.brightness, |s, v| s.brightness = v));
    color.add(&spin(st, "Contraste", "1 = sin cambio", (0.5, 2.0, 0.01), 2, |s| s.contrast, |s, v| s.contrast = v));
    color.add(&spin(st, "Saturación", "1 = sin cambio", (0.0, 3.0, 0.01), 2, |s| s.saturation, |s, v| s.saturation = v));
    color.add(&spin(st, "Gamma", "1 = sin cambio", (0.5, 2.0, 0.01), 2, |s| s.gamma, |s, v| s.gamma = v));
    let reset = gtk::Button::with_label("Restablecer filtros");
    reset.add_css_class("pill");
    reset.set_halign(gtk::Align::Center);
    reset.set_margin_top(12);
    let st2 = st.clone();
    reset.connect_clicked(move |_| {
        {
            let mut s = st2.enhance.borrow_mut();
            let model = s.model.clone();
            let scale = s.scale;
            *s = EnhanceSettings { model, scale, ..Default::default() };
        }
        refresh_widgets(&st2);
        schedule_preview(&st2);
    });
    color.add(&reset);
    page.add(&color);
    page.set_width_request(480);
    page.set_hexpand(false);
    paned.append(&page);
    paned.upcast()
}

// ---------------------------------------------------------------- pestaña Interpolar
fn interp_page(st: &Rc<App>) -> gtk::Widget {
    let page = adw::PreferencesPage::new();
    let group = adw::PreferencesGroup::builder().title("Interpolación de fotogramas (RIFE)")
        .description("Inventa fotogramas intermedios para que el vídeo sea más fluido, como Flowframes. \
                      Si tu clip ya viene de RIFE (×10) no hace falta.").build();
    let model = combo(&RIFE_MODELS);
    model.set_title("Modelo");
    model.set_subtitle("rife-v4.6: equilibrado · v4.25: más preciso · lite: más rápido · anime: para animación");
    let mult = adw::SpinRow::with_range(2.0, 4.0, 1.0);
    mult.set_title("Multiplicar fotogramas por");
    let scene = adw::SpinRow::with_range(5.0, 100.0, 1.0);
    scene.set_title("Detección de cortes de escena (%)");
    scene.set_subtitle("En un corte no inventa fotogramas (evita «fantasmas»). Más bajo = detecta más cortes");
    {
        let (st2, m, mu, sc) = (st.clone(), model.clone(), mult.clone(), scene.clone());
        st.refreshers.borrow_mut().push(Rc::new(move || {
            let s = st2.interp.borrow().clone();
            m.set_selected(RIFE_MODELS.iter().position(|x| *x == s.model).unwrap_or(0) as u32);
            mu.set_value(s.multiplier as f64);
            sc.set_value(s.scene_threshold as f64);
        }));
    }
    let fps_label = {
        let (st2, mu) = (st.clone(), mult.clone());
        Rc::new(move || {
            let base = st2.video.borrow().as_ref().map(|(_, i)| i.fps).unwrap_or(0.0);
            mu.set_subtitle(&if base > 0.0 {
                format!("{base:.2} fps → {:.2} fps", base * mu.value())
            } else {
                "×2 = el doble de fluido".into()
            });
        })
    };
    let st2 = st.clone();
    model.connect_selected_notify(move |r| if !st2.loading.get() {
        st2.interp.borrow_mut().model = RIFE_MODELS[r.selected() as usize].into()
    });
    let (st2, f) = (st.clone(), fps_label.clone());
    mult.adjustment().connect_value_changed(move |a| {
        if !st2.loading.get() {
            st2.interp.borrow_mut().multiplier = a.value() as u32;
        }
        f();
    });
    let st2 = st.clone();
    scene.adjustment().connect_value_changed(move |a| if !st2.loading.get() {
        st2.interp.borrow_mut().scene_threshold = a.value() as u32
    });
    st.refreshers.borrow_mut().push(fps_label);
    for r in [model.upcast_ref::<gtk::Widget>(), mult.upcast_ref(), scene.upcast_ref()] {
        group.add(r);
    }
    page.add(&group);
    page.upcast()
}

// ---------------------------------------------------------------- pestaña Exportar
fn export_page(st: &Rc<App>) -> gtk::Widget {
    let page = adw::PreferencesPage::new();
    let group = adw::PreferencesGroup::builder().title("Exportar").build();
    let codec = combo(&["H.264 (para subir a redes)", "H.265 (más pequeño)", "ProRes 422 HQ (máxima calidad, para editar)"]);
    codec.set_title("Formato");
    let crf = adw::SpinRow::with_range(0.0, 35.0, 1.0);
    crf.set_title("Calidad (CRF)");
    crf.set_subtitle("Menos = mejor y más pesado. 14 ≈ casi sin pérdida · 18 ≈ muy buena · 23 ≈ normal");
    let preset = combo(&PRESETS);
    preset.set_title("Velocidad de compresión");
    preset.set_subtitle("Más lento = archivo más pequeño con la misma calidad");
    let audio = adw::SwitchRow::builder().title("Conservar el audio").build();
    let folder = adw::ActionRow::builder().title("Carpeta de salida").build();
    let pick = gtk::Button::builder().icon_name("folder-open-symbolic").valign(gtk::Align::Center).build();
    let same = gtk::Button::builder().label("Junto al original").valign(gtk::Align::Center).build();
    folder.add_suffix(&same);
    folder.add_suffix(&pick);
    {
        let (st2, c, q, p, a, f) = (st.clone(), codec.clone(), crf.clone(), preset.clone(), audio.clone(), folder.clone());
        st.refreshers.borrow_mut().push(Rc::new(move || {
            let e = st2.export.borrow().clone();
            c.set_selected(match e.codec { Codec::H264 => 0, Codec::H265 => 1, Codec::ProRes => 2 });
            q.set_value(e.crf as f64);
            q.set_sensitive(e.codec != Codec::ProRes);
            p.set_selected(PRESETS.iter().position(|x| *x == e.preset).unwrap_or(5) as u32);
            p.set_sensitive(e.codec != Codec::ProRes);
            a.set_active(e.audio);
            f.set_subtitle(&e.folder.as_ref().map(|p| p.display().to_string())
                .unwrap_or_else(|| "Junto al vídeo original".into()));
        }));
    }
    let st2 = st.clone();
    codec.connect_selected_notify(move |r| {
        if st2.loading.get() { return; }
        st2.export.borrow_mut().codec = [Codec::H264, Codec::H265, Codec::ProRes][r.selected() as usize];
        refresh_widgets(&st2);
    });
    let st2 = st.clone();
    crf.adjustment().connect_value_changed(move |a| if !st2.loading.get() { st2.export.borrow_mut().crf = a.value() as u32 });
    let st2 = st.clone();
    preset.connect_selected_notify(move |r| if !st2.loading.get() {
        st2.export.borrow_mut().preset = PRESETS[r.selected() as usize].into()
    });
    let st2 = st.clone();
    audio.connect_active_notify(move |r| if !st2.loading.get() { st2.export.borrow_mut().audio = r.is_active() });
    let st2 = st.clone();
    same.connect_clicked(move |_| {
        st2.export.borrow_mut().folder = None;
        refresh_widgets(&st2);
    });
    let st2 = st.clone();
    pick.connect_clicked(move |_| {
        let dialog = gtk::FileDialog::builder().title("Carpeta de salida").modal(true).build();
        let st3 = st2.clone();
        dialog.select_folder(Some(&st2.window.clone()), gio::Cancellable::NONE, move |res| {
            if let Ok(f) = res {
                st3.export.borrow_mut().folder = f.path();
                refresh_widgets(&st3);
            }
        });
    });
    for r in [codec.upcast_ref::<gtk::Widget>(), crf.upcast_ref(), preset.upcast_ref(), audio.upcast_ref(),
              folder.upcast_ref()] {
        group.add(r);
    }
    page.add(&group);
    page.upcast()
}

// ---------------------------------------------------------------- pestaña Cola
struct RowWidgets {
    row: adw::ActionRow,
    bar: gtk::ProgressBar,
    state: gtk::Label,
    cancel: gtk::Button,
    open: gtk::Button,
}

fn queue_page(st: &Rc<App>) -> gtk::Widget {
    let page = adw::PreferencesPage::new();
    let group = adw::PreferencesGroup::builder().title("Cola")
        .description("Los vídeos se procesan de uno en uno para no saturar la gráfica").build();
    let clear = gtk::Button::builder().label("Quitar terminados").css_classes(["flat"]).build();
    let q = st.queue.clone();
    clear.connect_clicked(move |_| q.clear_finished());
    group.set_header_suffix(Some(&clear));
    let empty = adw::ActionRow::builder().title("Nada en cola")
        .subtitle("Abre un vídeo, ajusta y pulsa «Mejorar», «Interpolar» o «Mejorar + interpolar»").build();
    group.add(&empty);
    page.add(&group);
    let rows: Rc<RefCell<HashMap<u64, RowWidgets>>> = Rc::new(RefCell::new(HashMap::new()));
    let st2 = st.clone();
    QUEUE_UPDATE.with(move |slot| {
        *slot.borrow_mut() = Some(Box::new(move |items| {
            let mut rows = rows.borrow_mut();
            empty.set_visible(items.is_empty());
            rows.retain(|id, w| {
                let keep = items.iter().any(|i| i.id == *id);
                if !keep { group.remove(&w.row); }
                keep
            });
            for item in items {
                let w = rows.entry(item.id).or_insert_with(|| new_row(&st2, &group, item.id, &item.job));
                let p = &item.progress;
                w.bar.set_fraction(p.percent / 100.0);
                let (text, css) = match &item.status {
                    Status::Waiting => ("En cola".to_string(), ""),
                    Status::Running => (format!("{:.1} %", p.percent), ""),
                    Status::Done(_) => ("Terminado".to_string(), "success"),
                    Status::Failed(_) => ("Error".to_string(), "error"),
                    Status::Cancelled => ("Cancelado".to_string(), "dim-label"),
                };
                w.state.set_label(&text);
                if css.is_empty() {
                    w.state.set_css_classes(&["caption-heading"]);
                } else {
                    w.state.set_css_classes(&["caption-heading", css]);
                }
                let detail = match &item.status {
                    Status::Running if p.total > 0 => format!("{} · fotograma {}/{} · {:.1} fps · faltan {}",
                        p.stage, p.frame, p.total, p.fps, clock(p.remaining_s)),
                    Status::Running => "Preparando…".into(),
                    Status::Done(path) => path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                    Status::Failed(e) => e.clone(),
                    _ => kind_label(item.job.kind).into(),
                };
                w.row.set_subtitle(&glib::markup_escape_text(&detail));
                w.cancel.set_visible(matches!(item.status, Status::Waiting | Status::Running));
                w.open.set_visible(matches!(item.status, Status::Done(_)));
            }
        }));
    });
    page.upcast()
}

fn kind_label(kind: JobKind) -> &'static str {
    match kind {
        JobKind::Enhance => "Mejorar",
        JobKind::Interpolate => "Interpolar",
        JobKind::Both => "Mejorar + interpolar",
    }
}

fn clock(s: f64) -> String {
    let s = s.max(0.0) as u64;
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

fn new_row(st: &Rc<App>, group: &adw::PreferencesGroup, id: u64, job: &Job) -> RowWidgets {
    let row = adw::ActionRow::builder()
        .title(glib::markup_escape_text(&format!("{} — {}", job.input.file_name().unwrap_or_default().to_string_lossy(),
                                                  kind_label(job.kind))))
        .build();
    let col = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).valign(gtk::Align::Center)
        .width_request(220).build();
    let state = gtk::Label::builder().xalign(1.0).build();
    let bar = gtk::ProgressBar::new();
    bar.add_css_class("realce");
    col.append(&state);
    col.append(&bar);
    row.add_suffix(&col);
    let cancel = gtk::Button::builder().icon_name("process-stop-symbolic").css_classes(["flat"])
        .valign(gtk::Align::Center).tooltip_text("Cancelar").build();
    let q = st.queue.clone();
    cancel.connect_clicked(move |_| q.cancel(id));
    let open = gtk::Button::builder().icon_name("folder-open-symbolic").css_classes(["flat"])
        .valign(gtk::Align::Center).tooltip_text("Mostrar en la carpeta").build();
    let (q, w) = (st.queue.clone(), st.window.clone());
    open.connect_clicked(move |_| {
        if let Some(Status::Done(path)) = q.snapshot().into_iter().find(|i| i.id == id).map(|i| i.status) {
            gtk::FileLauncher::new(Some(&gio::File::for_path(path)))
                .open_containing_folder(Some(&w), gio::Cancellable::NONE, |_| {});
        }
    });
    row.add_suffix(&cancel);
    row.add_suffix(&open);
    group.add(&row);
    RowWidgets { row, bar, state, cancel, open }
}

fn add_job(st: &Rc<App>, kind: JobKind) -> bool {
    let Some((_, info)) = st.video.borrow().clone() else { return false };
    let (w, h) = if kind == JobKind::Interpolate {
        (info.width, info.height)
    } else {
        target_size(st.enhance.borrow().scale, (info.width, info.height))
    };
    let fps = if kind == JobKind::Enhance { info.fps } else { info.fps * st.interp.borrow().multiplier as f64 };
    if !too_heavy_for_playback(w, h, fps) {
        return add_job_now(st, kind);
    }
    let dialog = adw::AlertDialog::new(Some("Vídeo demasiado pesado"),
        Some(&format!("Saldría a {w}×{h} a {fps:.0} fps. Es tan pesado que la mayoría de reproductores, \
celulares y TikTok lo muestran con bloques y fallos, aunque el archivo esté bien.\n\n\
Para TikTok: deja el tamaño original y no uses «Fluido» en un edit que ya va a 60 fps.")));
    dialog.add_response("cancelar", "Cambiar ajustes");
    dialog.add_response("igual", "Crear igual");
    dialog.set_default_response(Some("cancelar"));
    dialog.set_close_response("cancelar");
    dialog.set_response_appearance("igual", adw::ResponseAppearance::Destructive);
    let st2 = st.clone();
    dialog.connect_response(None, move |_, r| {
        if r == "igual" {
            add_job_now(&st2, kind);
        }
    });
    dialog.present(Some(&st.toasts));
    false
}

fn add_job_now(st: &Rc<App>, kind: JobKind) -> bool {
    let Some((path, _)) = st.video.borrow().clone() else { return false };
    let export = st.export.borrow().clone();
    let job = Job { kind, output: pipeline::output_path(&path, &export, kind), input: path,
                    enhance: st.enhance.borrow().clone(), interp: st.interp.borrow().clone(), export };
    if st.queue.add(job).is_some() {
        toast(st, &format!("Añadido a la cola: {}", kind_label(kind)));
        true
    } else {
        toast(st, "Ese vídeo ya está en la cola");
        false
    }
}

// ---------------------------------------------------------------- presets
fn current_preset(st: &App, name: &str) -> Preset {
    Preset { name: name.into(), enhance: st.enhance.borrow().clone(), interp: st.interp.borrow().clone(),
             export: st.export.borrow().clone() }
}

fn presets_button(st: &Rc<App>) -> gtk::MenuButton {
    let popover = gtk::Popover::new();
    let button = gtk::MenuButton::builder().icon_name("view-more-symbolic").tooltip_text("Ajustes guardados")
        .popover(&popover).build();
    let st2 = st.clone();
    let pop = popover.clone();
    popover.connect_show(move |_| fill_presets(&st2, &pop));
    button
}

fn fill_presets(st: &Rc<App>, popover: &gtk::Popover) {
    let col = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).margin_top(8).margin_bottom(8)
        .margin_start(8).margin_end(8).width_request(330).build();
    let section = |text: &str| gtk::Label::builder().label(text).xalign(0.0).css_classes(["heading"]).build();
    col.append(&section("De fábrica"));
    let apply = |st: &Rc<App>, p: Preset, pop: &gtk::Popover| {
        *st.enhance.borrow_mut() = p.enhance;
        *st.interp.borrow_mut() = p.interp;
        *st.export.borrow_mut() = p.export;
        refresh_widgets(st);
        schedule_preview(st);
        toast(st, &format!("Ajustes aplicados: {}", p.name));
        pop.popdown();
    };
    for p in factory_presets() {
        let b = gtk::Button::builder().label(&p.name).css_classes(["flat"]).build();
        let (st2, pop) = (st.clone(), popover.clone());
        b.connect_clicked(move |_| apply(&st2, p.clone(), &pop));
        col.append(&b);
    }
    let user = load_presets_from(&user_presets_path());
    if !user.is_empty() {
        col.append(&section("Tuyos"));
    }
    for p in user {
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        let b = gtk::Button::builder().label(&p.name).css_classes(["flat"]).hexpand(true).build();
        let (st2, pop, p2) = (st.clone(), popover.clone(), p.clone());
        b.connect_clicked(move |_| apply(&st2, p2.clone(), &pop));
        let del = gtk::Button::builder().icon_name("user-trash-symbolic").css_classes(["flat"]).build();
        let (st2, pop, name) = (st.clone(), popover.clone(), p.name.clone());
        del.connect_clicked(move |_| {
            let mut list = load_presets_from(&user_presets_path());
            list.retain(|x| x.name != name);
            let _ = save_presets_to(&user_presets_path(), &list);
            fill_presets(&st2, &pop);
        });
        line.append(&b);
        line.append(&del);
        col.append(&line);
    }
    col.append(&section("Guardar los ajustes actuales"));
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let entry = gtk::Entry::builder().placeholder_text("Nombre (p. ej. «Kanna 1080p»)").hexpand(true).build();
    let save = gtk::Button::builder().label("Guardar").css_classes(["suggested-action"]).build();
    let (st2, pop, e2) = (st.clone(), popover.clone(), entry.clone());
    save.connect_clicked(move |_| {
        let name = e2.text().trim().to_string();
        if name.is_empty() { return; }
        let mut list = load_presets_from(&user_presets_path());
        list.retain(|x| x.name != name);
        list.push(current_preset(&st2, &name));
        let _ = save_presets_to(&user_presets_path(), &list);
        toast(&st2, &format!("Guardado: {name}"));
        pop.popdown();
    });
    line.append(&entry);
    line.append(&save);
    col.append(&line);
    popover.set_child(Some(&col));
}

// ---------------------------------------------------------------- varios
fn update_temperature(label: &gtk::Label) {
    let Ok(paths) = std::fs::read_dir("/sys/class/drm") else { return };
    for card in paths.flatten() {
        let hw = card.path().join("device/hwmon");
        let Ok(mons) = std::fs::read_dir(&hw) else { continue };
        for mon in mons.flatten() {
            for name in ["temp2_input", "temp1_input"] {
                if let Ok(v) = std::fs::read_to_string(mon.path().join(name)) {
                    if let Ok(milli) = v.trim().parse::<f64>() {
                        let c = milli / 1000.0;
                        label.set_label(&format!("Gráfica {c:.0} °C"));
                        label.set_css_classes(&["realce-temp", if c >= 100.0 { "error" } else if c >= 90.0 { "warning" } else { "dim-label" }]);
                        return;
                    }
                }
            }
        }
    }
}

fn on_close(st: &Rc<App>, window: &adw::ApplicationWindow) -> glib::Propagation {
    let _ = save_presets_to(&last_path(), &[current_preset(st, "último")]);
    if !st.queue.busy() {
        return glib::Propagation::Proceed;
    }
    let dialog = adw::AlertDialog::new(Some("Hay vídeos procesándose"),
        Some("Si cierras, se cancelan los trabajos de la cola."));
    dialog.add_response("seguir", "Seguir trabajando");
    dialog.add_response("cerrar", "Cancelar y cerrar");
    dialog.set_response_appearance("cerrar", adw::ResponseAppearance::Destructive);
    let (q, w) = (st.queue.clone(), window.clone());
    dialog.connect_response(None, move |_, response| {
        if response == "cerrar" {
            q.cancel_all();
            let (q, w) = (q.clone(), w.clone());
            // esperar a que se maten ffmpeg/video2x antes de salir
            glib::timeout_add_local(Duration::from_millis(200), move || {
                if q.busy() { return glib::ControlFlow::Continue; }
                w.destroy();
                glib::ControlFlow::Break
            });
        }
    });
    dialog.present(Some(window));
    glib::Propagation::Stop
}
