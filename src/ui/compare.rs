//! Comparador antes/después: una imagen partida por una barra que se arrastra (como Topaz).

use gtk::prelude::*;
use gtk::cairo;
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Default)]
struct State {
    before: Option<cairo::ImageSurface>,
    after: Option<cairo::ImageSurface>,
    size: (i32, i32),
    split: f64, // 0..1, dónde está la barra
    actual_size: bool,
    message: String,
    busy: bool,
}

#[derive(Clone)]
pub struct Compare {
    pub area: gtk::DrawingArea,
    state: Rc<RefCell<State>>,
}

fn surface(rgb: &[u8], w: i32, h: i32) -> Option<cairo::ImageSurface> {
    let stride = cairo::Format::Rgb24.stride_for_width(w as u32).ok()?;
    let mut data = vec![0u8; (stride * h) as usize];
    for y in 0..h as usize {
        for x in 0..w as usize {
            let s = (y * w as usize + x) * 3;
            let d = y * stride as usize + x * 4;
            data[d] = rgb[s + 2];
            data[d + 1] = rgb[s + 1];
            data[d + 2] = rgb[s];
        }
    }
    cairo::ImageSurface::create_for_data(data, cairo::Format::Rgb24, w, h, stride).ok()
}

impl Compare {
    pub fn new() -> Compare {
        let area = gtk::DrawingArea::builder().hexpand(true).vexpand(true).build();
        let state = Rc::new(RefCell::new(State { split: 0.5, message: "Abre un vídeo para ver la vista previa".into(),
                                                 ..Default::default() }));
        let cmp = Compare { area: area.clone(), state: state.clone() };
        let st = state.clone();
        area.set_draw_func(move |area, cr, aw, ah| draw(&st.borrow(), area, cr, aw as f64, ah as f64));

        let drag = gtk::GestureDrag::new();
        let (st, a2) = (state.clone(), area.clone());
        drag.connect_drag_begin(move |_, x, _| set_split(&st, &a2, x));
        let (st, a2) = (state.clone(), area.clone());
        drag.connect_drag_update(move |g, dx, _| {
            if let Some((x, _)) = g.start_point() {
                set_split(&st, &a2, x + dx);
            }
        });
        area.add_controller(drag);
        cmp
    }

    pub fn set_images(&self, before: &[u8], after: &[u8], w: u32, h: u32) {
        let mut st = self.state.borrow_mut();
        st.before = surface(before, w as i32, h as i32);
        st.after = surface(after, w as i32, h as i32);
        st.size = (w as i32, h as i32);
        st.busy = false;
        st.message.clear();
        drop(st);
        self.area.queue_draw();
    }

    pub fn set_busy(&self, busy: bool) {
        self.state.borrow_mut().busy = busy;
        self.area.queue_draw();
    }

    pub fn set_message(&self, text: &str) {
        let mut st = self.state.borrow_mut();
        st.message = text.into();
        st.busy = false;
        drop(st);
        self.area.queue_draw();
    }

    /// Alterna entre «ajustar a la ventana» y «tamaño real (100 %)».
    pub fn toggle_actual_size(&self) -> bool {
        let mut st = self.state.borrow_mut();
        st.actual_size = !st.actual_size;
        let v = st.actual_size;
        drop(st);
        self.area.queue_draw();
        v
    }
}

fn layout(st: &State, aw: f64, ah: f64) -> (f64, f64, f64) {
    let (w, h) = (st.size.0 as f64, st.size.1 as f64);
    let scale = if st.actual_size { 1.0 } else { (aw / w).min(ah / h).min(4.0) };
    ((aw - w * scale) / 2.0, (ah - h * scale) / 2.0, scale)
}

fn set_split(state: &Rc<RefCell<State>>, area: &gtk::DrawingArea, x: f64) {
    let mut st = state.borrow_mut();
    if st.size.0 == 0 {
        return;
    }
    let (ox, _, scale) = layout(&st, area.width() as f64, area.height() as f64);
    st.split = ((x - ox) / (st.size.0 as f64 * scale)).clamp(0.0, 1.0);
    drop(st);
    area.queue_draw();
}

fn label(cr: &cairo::Context, text: &str, x: f64, y: f64) {
    cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
    cr.set_font_size(13.0);
    let ext = cr.text_extents(text).ok();
    let tw = ext.map(|e| e.width()).unwrap_or(40.0);
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.55);
    rounded(cr, x - 8.0, y - 17.0, tw + 16.0, 24.0, 12.0);
    let _ = cr.fill();
    cr.set_source_rgb(1.0, 1.0, 1.0);
    cr.move_to(x, y);
    let _ = cr.show_text(text);
}

fn rounded(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -std::f64::consts::FRAC_PI_2, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, std::f64::consts::FRAC_PI_2);
    cr.arc(x + r, y + h - r, r, std::f64::consts::FRAC_PI_2, std::f64::consts::PI);
    cr.arc(x + r, y + r, r, std::f64::consts::PI, 1.5 * std::f64::consts::PI);
    cr.close_path();
}

fn draw(st: &State, _area: &gtk::DrawingArea, cr: &cairo::Context, aw: f64, ah: f64) {
    cr.set_source_rgb(0.06, 0.04, 0.05);
    let _ = cr.paint();
    if let (Some(before), Some(after)) = (&st.before, &st.after) {
        let (ox, oy, scale) = layout(st, aw, ah);
        let (w, h) = (st.size.0 as f64, st.size.1 as f64);
        let cut = w * st.split;
        for (surface, x0, x1) in [(before, 0.0, cut), (after, cut, w)] {
            let _ = cr.save();
            cr.rectangle(ox + x0 * scale, oy, (x1 - x0) * scale, h * scale);
            cr.clip();
            cr.translate(ox, oy);
            cr.scale(scale, scale);
            let _ = cr.set_source_surface(surface, 0.0, 0.0);
            cr.source().set_filter(if scale >= 1.0 { cairo::Filter::Nearest } else { cairo::Filter::Good });
            let _ = cr.paint();
            let _ = cr.restore();
        }
        // barra y asa
        let x = ox + cut * scale;
        cr.set_source_rgb(1.0, 0.42, 0.62);
        cr.set_line_width(2.0);
        cr.move_to(x, oy);
        cr.line_to(x, oy + h * scale);
        let _ = cr.stroke();
        cr.arc(x, oy + h * scale / 2.0, 14.0, 0.0, 2.0 * std::f64::consts::PI);
        let _ = cr.fill();
        cr.set_source_rgb(1.0, 1.0, 1.0);
        cr.set_font_size(14.0);
        cr.move_to(x - 9.0, oy + h * scale / 2.0 + 5.0);
        let _ = cr.show_text("◂▸");
        label(cr, "Antes", ox.max(0.0) + 14.0, oy.max(0.0) + 28.0);
        label(cr, "Después", (ox + w * scale).min(aw) - 84.0, oy.max(0.0) + 28.0);
    }
    let text = if st.busy { "Calculando vista previa…".to_string() } else { st.message.clone() };
    if !text.is_empty() {
        cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Normal);
        cr.set_font_size(15.0);
        let tw = cr.text_extents(&text).map(|e| e.width()).unwrap_or(200.0);
        let (x, y) = ((aw - tw) / 2.0, if st.before.is_some() { ah - 24.0 } else { ah / 2.0 });
        if st.before.is_some() {
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.6);
            rounded(cr, x - 12.0, y - 20.0, tw + 24.0, 30.0, 15.0);
            let _ = cr.fill();
        }
        cr.set_source_rgb(0.85, 0.75, 0.8);
        cr.move_to(x, y);
        let _ = cr.show_text(&text);
    }
}

