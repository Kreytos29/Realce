#!/usr/bin/env python3
"""Instala los modelos de Realce en ~/.local/share/realce/models/<id>/ (model.param, model.bin, info.json).

- Copia los que ya trae video2x (Real-ESRGAN y Real-CUGAN).
- Descarga de su fuente oficial y convierte a ncnn (con pnnx) los modelos públicos tipo Proteus.

Uso:  ~/.cache/realce-tools/bin/python tools/install_models.py      (crea el venv con: python -m venv ~/.cache/realce-tools && pip install pnnx onnx)
"""
from __future__ import annotations

import json
import shutil
import subprocess
import sys
import urllib.request
import zipfile
from pathlib import Path

DEST = Path.home() / ".local/share/realce/models"
CACHE = Path.home() / ".cache/realce-dl"
PNNX = Path(sys.executable).parent / "pnnx"
V2X = Path("/usr/share/video2x/models")
JANAI = "https://github.com/the-database/mpv-AnimeJaNai/releases/download/3.0.0/2x_AnimeJaNai_HD_V3_ModelsOnly.zip"
PROTEUS_API = "https://api.github.com/repos/Sirosky/Upscale-Hub/releases"

# id: (nombre, descripción, licencia, fuente)
BUNDLED = {
    "realesr-animevideov3-x2": ("Real-ESRGAN Anime Video 2x", "Rápido, para vídeo de anime", "BSD-3-Clause",
                                "realesrgan/realesr-animevideov3-x2"),
    "realesr-animevideov3-x4": ("Real-ESRGAN Anime Video 4x", "Rápido, anime, 4 veces", "BSD-3-Clause",
                                "realesrgan/realesr-animevideov3-x4"),
    "realesrgan-plus-anime-x4": ("Real-ESRGAN Plus Anime 4x", "Más detalle, lento", "BSD-3-Clause",
                                 "realesrgan/realesrgan-plus-anime-x4"),
    "realesrgan-plus-x4": ("Real-ESRGAN Plus 4x (real)", "Vídeo real/fotografía, lento", "BSD-3-Clause",
                           "realesrgan/realesrgan-plus-x4"),
    "realcugan-conservative": ("Real-CUGAN 2x conservador", "Anime, respeta el original", "MIT",
                               "realcugan/models-se/up2x-conservative"),
    "realcugan-no-denoise": ("Real-CUGAN 2x sin quitar ruido", "Anime, máximo detalle", "MIT",
                             "realcugan/models-se/up2x-no-denoise"),
    "realcugan-denoise1x": ("Real-CUGAN 2x ruido 1", "Anime, limpia ruido suave", "MIT",
                            "realcugan/models-se/up2x-denoise1x"),
    "realcugan-denoise2x": ("Real-CUGAN 2x ruido 2", "Anime, limpia ruido medio", "MIT",
                            "realcugan/models-se/up2x-denoise2x"),
    "realcugan-denoise3x": ("Real-CUGAN 2x ruido 3", "Anime, limpia mucho (suaviza)", "MIT",
                            "realcugan/models-se/up2x-denoise3x"),
}
JANAI_MODELS = {
    "animejanai-v3": ("AnimeJaNai V3", "Anime HD, natural y fiel (el más parecido a Proteus para anime)",
                      "2x_AnimeJaNai_HD_V3_Compact"),
    "animejanai-v3-rapido": ("AnimeJaNai V3 rápido", "Igual que V3, más rápido y algo menos fino",
                             "2x_AnimeJaNai_HD_V3_UltraCompact"),
    "animejanai-v3-sharp": ("AnimeJaNai V3 Sharp", "Anime HD con más nitidez", "2x_AnimeJaNai_HD_V3Sharp1_Compact"),
    "animejanai-sd": ("AnimeJaNai SD", "Anime de baja calidad (480p, capturas viejas)",
                      "2x_AnimeJaNai_SD_V1beta34_Compact"),
}


def blobs(param: Path) -> tuple[str, str]:
    lines = [l.split() for l in param.read_text().splitlines()[2:] if l.strip()]
    inp = next(l for l in lines if l[0] == "Input")
    last = lines[-1]
    n_in, n_out = int(last[2]), int(last[3])
    return inp[4], last[4 + n_in + n_out - 1]


def install(model_id: str, param: Path, binary: Path, name: str, description: str, license_: str, source: str):
    folder = DEST / model_id
    folder.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(param, folder / "model.param")
    shutil.copyfile(binary, folder / "model.bin")
    input_blob, output_blob = blobs(folder / "model.param")
    (folder / "info.json").write_text(json.dumps({
        "name": name, "description": description, "license": license_, "source": source,
        "input": input_blob, "output": output_blob}, ensure_ascii=False, indent=2))
    print(f"✓ {model_id}: {name}  (entrada {input_blob}, salida {output_blob})")


def convert(onnx: Path) -> tuple[Path, Path]:
    subprocess.run([str(PNNX), str(onnx), "inputshape=[1,3,64,64]"], cwd=onnx.parent, check=True,
                   capture_output=True)
    return onnx.with_suffix(".ncnn.param"), onnx.with_suffix(".ncnn.bin")


def download(url: str, path: Path) -> Path:
    if not path.exists():
        urllib.request.urlretrieve(url, path)
    return path


def main() -> None:
    CACHE.mkdir(parents=True, exist_ok=True)
    for model_id, (name, description, license_, rel) in BUNDLED.items():
        install(model_id, V2X / f"{rel}.param", V2X / f"{rel}.bin", name, description, license_, "video2x")

    zip_path = download(JANAI, CACHE / "janai-v3.zip")
    with zipfile.ZipFile(zip_path) as archive:
        archive.extractall(CACHE)
    folder = CACHE / "2x_AnimeJaNai_HD_V3_ModelsOnly"
    for model_id, (name, description, stem) in JANAI_MODELS.items():
        param, binary = convert(folder / f"{stem}.onnx")
        install(model_id, param, binary, name, description, "CC-BY-NC-SA-4.0 (uso no comercial)", JANAI)

    releases = json.load(urllib.request.urlopen(PROTEUS_API))
    url = next(a["browser_download_url"] for r in releases for a in r["assets"]
               if a["name"] == "2x_OpenProteus_Compact_i2_70K_fp32.onnx")
    param, binary = convert(download(url, CACHE / "OpenProteus.onnx"))
    install("openproteus", param, binary, "Open Proteus",
            "Alternativa libre a Proteus: vídeo real HD, muy fiel, sin sobreafilar", "CC-BY-4.0", url)


if __name__ == "__main__":
    main()
