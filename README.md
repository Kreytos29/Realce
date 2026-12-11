# Realce

Mejora, reescala e interpola vídeos con IA en Linux (AMD/Vulkan) — el «Topaz + Flowframes» de Andrew.

- **Mejorar**: modelo de IA (AnimeJaNai V3, Open Proteus, Real-CUGAN, Real-ESRGAN), tamaño final (mismo, 1,5×–4×,
  exacto), reducir ruido, arreglar compresión, nitidez, quitar bandas, grano y color. **Vista previa antes/después**
  con barra arrastrable y botón 100 %.
- **Interpolar**: RIFE (v4.6, v4.25, lite, anime, UHD), ×2/×3/×4, detección de cortes de escena.
- **Exportar**: H.264 / H.265 / ProRes 422 HQ, CRF, velocidad, audio, carpeta.
- **Cola**: de uno en uno, progreso (%, fotograma, fps, tiempo restante), cancelar. Temperatura de la gráfica arriba.
- **Ajustes guardados**: de fábrica y propios (menú ⋮). Los últimos ajustes se recuerdan.

## Instalar
    ~/.cache/realce-tools/bin/python tools/install_models.py   # modelos (ver tools/README.md)
    cargo build --release && install -Dm755 target/release/realce ~/.local/bin/realce
    install -Dm644 data/realce.desktop ~/.local/share/applications/realce.desktop
    install -Dm644 data/io.github.andrew.Realce.svg ~/.local/share/icons/hicolor/scalable/apps/

Desde la terminal: `realce video.mp4` (abre) o `REALCE_ENCOLAR=mejorar|interpolar|ambos realce video.mp4` (encola).

## Cómo funciona
`ffmpeg` decodifica a RGB → motor propio en Rust sobre **ncnn + Vulkan** (FFI a libncnn; mide la escala y el borde
de cada modelo; teselas de 256 px con margen, 2 en paralelo) → `ffmpeg` codifica con los filtros. Sin imágenes en
disco. La interpolación usa `video2x -p rife`. Pruebas: `cargo test` (motor, ajustes, tubería, cola).
