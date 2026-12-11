# Modelos de Realce
Se instalan en `~/.local/share/realce/models/<id>/` (`model.param`, `model.bin`, `info.json`).

    python -m venv ~/.cache/realce-tools && ~/.cache/realce-tools/bin/pip install pnnx onnx
    ~/.cache/realce-tools/bin/python tools/install_models.py

Fuentes: video2x (Real-ESRGAN, Real-CUGAN), AnimeJaNai V3 (the-database/mpv-AnimeJaNai 3.0.0, CC-BY-NC-SA),
Open Proteus (Sirosky/Upscale-Hub). AnimeSharp V3/V4 no se incluyen: su conversión deja capas Tensor.reshape
que ncnn no ejecuta.
