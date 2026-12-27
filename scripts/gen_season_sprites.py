#!/usr/bin/env python3
"""
离线预生成指定赛季《云顶之弈》全套棋子 48° 俯视静止造型透明底模板 (sprites/*.png)。

设计原则 (KISS):
- 客户端 .exe 不包含任何 3D 渲染器，仅读取静态 PNG 目录 `data/seasons/<season_id>/sprites/`；
- 本离线脚本从 modelviewer.lol 公开 CDN 拉取对应赛季 glTF 2.0 (Idle 备战静止姿态) 与 .tex 贴图，
  按云顶之弈标准 48° 俯视相机离线光栅化为 96x96 透明底 PNG 作为开箱即用底座；
- 玩家在客户端内通过看视频或截图一键点选保存的 `<英雄名>_ingame.png` 拥有更高匹配优先级。
"""

import argparse
import concurrent.futures
import io
import json
import math
import os
import re
import struct
import sys
import urllib.request
from pathlib import Path

import numpy as np
from PIL import Image

USER_AGENT = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) TFT-Harness-SpriteGen/1.0"

EN_NAME_ALIASES = {
    "renataglasc": "renata",
    "tibbers": "annietibbers",
    "wukong": "monkeyking",
    "akalikda": "akali",
}

SKIP_MESH_KEYWORDS = (
    "vfx",
    "fire",
    "glow",
    "outline",
    "shadow",
    "recall",
    "djkeyboard",
    "djgourd",
    "holo",
    "particle",
    "beam",
    "aura",
)


def http_get(url: str, timeout: int = 20) -> bytes:
    req = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
    with urllib.request.urlopen(req, timeout=timeout) as resp:
        return resp.read()


def decode_riot_tex(tex_bytes: bytes) -> np.ndarray:
    if len(tex_bytes) < 16:
        return np.full((64, 64, 4), 200, dtype=np.uint8)
    magic, w, h, _b8, fmt, _b10, _b11 = struct.unpack_from("<4sHHBBBB", tex_bytes, 0)
    if magic != b"TEX\x00" or w < 4 or h < 4:
        return np.full((64, 64, 4), 200, dtype=np.uint8)
    if fmt == 0x0C:
        bpp, fourcc = 16, b"DXT5"
    elif fmt in (0x0A, 0x0B):
        bpp, fourcc = 8, b"DXT1"
    else:
        return np.full((64, 64, 4), 200, dtype=np.uint8)

    bw = max(1, (w + 3) // 4)
    bh = max(1, (h + 3) // 4)
    mip0_size = bw * bh * bpp
    if len(tex_bytes) < 12 + mip0_size:
        return np.full((64, 64, 4), 200, dtype=np.uint8)
    raw_dxt = tex_bytes[-mip0_size:]
    dds_hdr = b"DDS " + struct.pack(
        "<7I44x", 124, 0x1 | 0x2 | 0x4 | 0x1000 | 0x80000, h, w, mip0_size, 0, 1
    )
    pf = struct.pack("<2I4s5I", 32, 0x4, fourcc, 0, 0, 0, 0, 0)
    caps = struct.pack("<5I", 0x1000, 0, 0, 0, 0)
    img = Image.open(io.BytesIO(dds_hdr + pf + caps + raw_dxt)).convert("RGBA")
    return np.array(img, dtype=np.uint8)


def quat_to_mat3(q: np.ndarray) -> np.ndarray:
    x, y, z, w = float(q[0]), float(q[1]), float(q[2]), float(q[3])
    n = math.sqrt(x * x + y * y + z * z + w * w)
    if n > 1e-6:
        x, y, z, w = x / n, y / n, z / n, w / n
    return np.array(
        [
            [1 - 2 * (y * y + z * z), 2 * (x * y - z * w), 2 * (x * z + y * w)],
            [2 * (x * y + z * w), 1 - 2 * (x * x + z * z), 2 * (y * z - x * w)],
            [2 * (x * z - y * w), 2 * (y * z + x * w), 1 - 2 * (x * x + y * y)],
        ],
        dtype=np.float32,
    )


def render_tft_unit(set_slug: str, unit_id: str, out_size: int = 96) -> Image.Image:
    base = f"https://assets.modelviewer.lol/tft/{set_slug}/models/{unit_id}"

    def fetch(rel_path: str) -> bytes:
        return http_get(f"{base}/{rel_path}")

    mjson = json.loads(fetch("model.json").decode("utf-8"))
    try:
        tft_look = json.loads(fetch("tft.json").decode("utf-8"))
    except Exception:
        tft_look = {}

    all_tex_files = [
        f["path"]
        for f in mjson.get("files", [])
        if f.get("path", "").endswith(".tex")
    ]
    tex_files = [
        p
        for p in all_tex_files
        if not any(
            bad in p.lower()
            for bad in ("noise", "black", "white", "blank", "mask", "normal", "_n.", "_m.")
        )
    ] or all_tex_files

    tex_cache = {}

    def get_tex(p: str) -> np.ndarray:
        if p not in tex_cache:
            tex_cache[p] = decode_riot_tex(fetch(p))
        return tex_cache[p]

    default_tex_path = next(
        (p for p in tex_files if "_c.tex" in p.lower() or "tx_cm" in p.lower()),
        tex_files[0] if tex_files else None,
    )
    fallback_tex = (
        get_tex(default_tex_path)
        if default_tex_path
        else np.full((64, 64, 4), 200, dtype=np.uint8)
    )

    slot_tex = {}
    for mat in tft_look.get("materials", []):
        slot = mat.get("slot", "")
        mat_str = json.dumps(mat)
        chosen = None
        for tp in tex_files:
            stem = tp.split("/")[-1].replace(".tex", "")
            if stem in mat_str and ("_c" in stem.lower() or "tx_cm" in stem.lower()):
                chosen = tp
                break
        if not chosen:
            for tp in tex_files:
                stem = tp.split("/")[-1].replace(".tex", "")
                if stem in mat_str:
                    chosen = tp
                    break
        if chosen:
            slot_tex[slot] = get_tex(chosen)

    glb = fetch("model.glb")
    c0_len, _ = struct.unpack_from("<II", glb, 12)
    gltf = json.loads(glb[20 : 20 + c0_len].decode("utf-8"))
    bin_buf = glb[20 + c0_len + 8 :]

    def read_acc(idx: int) -> np.ndarray:
        acc = gltf["accessors"][idx]
        bv = gltf["bufferViews"][acc["bufferView"]]
        off = bv.get("byteOffset", 0) + acc.get("byteOffset", 0)
        cnt = acc["count"]
        ncomp = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4, "MAT4": 16}[acc["type"]]
        dt = {
            5120: np.int8,
            5121: np.uint8,
            5122: np.int16,
            5123: np.uint16,
            5125: np.uint32,
            5126: np.float32,
        }[acc["componentType"]]
        stride = bv.get("byteStride", 0)
        item_sz = np.dtype(dt).itemsize * ncomp
        if stride and stride != item_sz:
            raw = np.frombuffer(
                bin_buf, dtype=np.uint8, count=cnt * stride, offset=off
            ).reshape(cnt, stride)[:, :item_sz]
            arr = np.frombuffer(raw.tobytes(), dtype=dt)
        else:
            arr = np.frombuffer(bin_buf, dtype=dt, count=cnt * ncomp, offset=off)
        return arr.reshape(cnt, ncomp) if ncomp > 1 else arr

    nodes = gltf.get("nodes", [])
    trs = [
        [
            np.array(nd.get("translation", [0, 0, 0]), dtype=np.float32),
            np.array(nd.get("rotation", [0, 0, 0, 1]), dtype=np.float32),
            np.array(nd.get("scale", [1, 1, 1]), dtype=np.float32),
        ]
        for nd in nodes
    ]

    anims = gltf.get("animations", [])
    idle_anim = next(
        (a for a in anims if "idle1" in a.get("name", "").lower()),
        next((a for a in anims if "idle" in a.get("name", "").lower()), None),
    )
    if idle_anim:
        for ch in idle_anim.get("channels", []):
            target = ch.get("target", {})
            if "node" not in target:
                continue
            nid, path = target["node"], target.get("path", "")
            sampler = idle_anim["samplers"][ch["sampler"]]
            v0 = read_acc(sampler["output"])[0]
            if path == "translation":
                trs[nid][0] = v0
            elif path == "rotation":
                trs[nid][1] = v0
            elif path == "scale":
                trs[nid][2] = v0

    local_mats = []
    for i, nd in enumerate(nodes):
        if "matrix" in nd and idle_anim is None:
            m = np.array(nd["matrix"], dtype=np.float32).reshape(4, 4).T
        else:
            t, r, s = trs[i]
            m = np.eye(4, dtype=np.float32)
            m[:3, :3] = quat_to_mat3(r) * s[None, :]
            m[:3, 3] = t
        local_mats.append(m)

    parents = {c: i for i, nd in enumerate(nodes) for c in nd.get("children", [])}
    global_mats = [None] * len(nodes)

    def get_global(i: int) -> np.ndarray:
        if global_mats[i] is None:
            p = parents.get(i)
            global_mats[i] = local_mats[i] if p is None else (get_global(p) @ local_mats[i])
        return global_mats[i]

    for i in range(len(nodes)):
        get_global(i)

    joint_mats = None
    if gltf.get("skins"):
        skin = gltf["skins"][0]
        ibms = read_acc(skin["inverseBindMatrices"]).reshape(-1, 4, 4).transpose(0, 2, 1)
        joint_mats = np.array(
            [get_global(j) @ ibms[k] for k, j in enumerate(skin["joints"])],
            dtype=np.float32,
        )

    # 云顶之弈棋盘/备战席俯视朝向: 偏航 -22°, 俯仰 48°
    yaw, pitch = math.radians(-22.0), math.radians(48.0)
    ry = np.array(
        [
            [math.cos(yaw), 0, math.sin(yaw)],
            [0, 1, 0],
            [-math.sin(yaw), 0, math.cos(yaw)],
        ],
        dtype=np.float32,
    )
    rx = np.array(
        [
            [1, 0, 0],
            [0, math.cos(pitch), -math.sin(pitch)],
            [0, math.sin(pitch), math.cos(pitch)],
        ],
        dtype=np.float32,
    )
    rot = rx @ ry

    meshes = gltf.get("meshes", [])
    non_lod_meshes = [
        m for m in meshes if "lod0" not in m.get("name", "").lower()
    ]
    use_meshes = non_lod_meshes if non_lod_meshes else meshes

    def collect_draws(filter_strict: bool):
        verts_acc, draws = [], []
        for m in use_meshes:
            mname = m.get("name", "")
            low = mname.lower()
            if filter_strict and any(k in low for k in SKIP_MESH_KEYWORDS):
                continue
            tex = slot_tex.get(mname, fallback_tex)
            for prim in m.get("primitives", []):
                attrs = prim.get("attributes", {})
                if "POSITION" not in attrs or "indices" not in prim:
                    continue
                pos = read_acc(attrs["POSITION"]).astype(np.float32)
                uv = (
                    read_acc(attrs["TEXCOORD_0"]).astype(np.float32)
                    if "TEXCOORD_0" in attrs
                    else np.zeros((len(pos), 2), dtype=np.float32)
                )
                idx = read_acc(prim["indices"]).reshape(-1, 3)
                if joint_mats is not None and "JOINTS_0" in attrs and "WEIGHTS_0" in attrs:
                    j = read_acc(attrs["JOINTS_0"])
                    w = read_acc(attrs["WEIGHTS_0"]).astype(np.float32)
                    w_sum = w.sum(axis=1, keepdims=True)
                    w = np.where(w_sum > 1e-5, w / np.maximum(w_sum, 1e-5), w)
                    mats = (joint_mats[j] * w[:, :, None, None]).sum(axis=1)
                    pos4 = np.concatenate(
                        [pos, np.ones((len(pos), 1), dtype=np.float32)], axis=1
                    )
                    skinned = np.einsum("nij,nj->ni", mats, pos4)[:, :3]
                else:
                    skinned = pos
                v_cam = (rot @ skinned.T).T
                verts_acc.append(v_cam)
                draws.append((v_cam, uv, idx, tex))
        return verts_acc, draws

    all_verts, draw_calls = collect_draws(True)
    if not all_verts:
        all_verts, draw_calls = collect_draws(False)

    # 先以 160x160 超采样光栅化再 LANCZOS 缩至 96x96，抗锯齿且轮廓锐利
    W = H = 160
    zbuf = np.full((H, W), -1e9, dtype=np.float32)
    img = np.zeros((H, W, 4), dtype=np.uint8)
    cat = np.concatenate(all_verts, axis=0)
    # 使用 1%~99% 分位数去除极端飘带离群点，保证角色主体饱满居中
    mn = np.percentile(cat, 1.0, axis=0)
    mx = np.percentile(cat, 99.0, axis=0)
    span = max(float(mx[0] - mn[0]), float(mx[1] - mn[1]), 1e-4)
    scale = (W * 0.86) / span
    cx_mid, cy_mid = float(mn[0] + mx[0]) * 0.5, float(mn[1] + mx[1]) * 0.5

    for v_cam, uv, idx, tex in draw_calls:
        th, tw = tex.shape[:2]
        sx = (v_cam[:, 0] - cx_mid) * scale + W * 0.5
        sy = H * 0.5 - (v_cam[:, 1] - cy_mid) * scale
        sz = v_cam[:, 2]

        for i0, i1, i2 in idx:
            x0, y0, z0 = float(sx[i0]), float(sy[i0]), float(sz[i0])
            x1, y1, z1 = float(sx[i1]), float(sy[i1]), float(sz[i1])
            x2, y2, z2 = float(sx[i2]), float(sy[i2]), float(sz[i2])
            minx = max(int(min(x0, x1, x2)), 0)
            maxx = min(int(max(x0, x1, x2)) + 1, W - 1)
            miny = max(int(min(y0, y1, y2)), 0)
            maxy = min(int(max(y0, y1, y2)) + 1, H - 1)
            denom = (y1 - y2) * (x0 - x2) + (x2 - x1) * (y0 - y2)
            if minx > maxx or miny > maxy or abs(denom) < 1e-5:
                continue

            xs = np.arange(minx, maxx + 1, dtype=np.float32) + 0.5
            ys = np.arange(miny, maxy + 1, dtype=np.float32) + 0.5
            gx, gy = np.meshgrid(xs, ys)
            inv_d = 1.0 / denom
            w0 = ((y1 - y2) * (gx - x2) + (x2 - x1) * (gy - y2)) * inv_d
            w1 = ((y2 - y0) * (gx - x2) + (x0 - x2) * (gy - y2)) * inv_d
            w2 = 1.0 - w0 - w1
            inside = (w0 >= 0.0) & (w1 >= 0.0) & (w2 >= 0.0)
            if not np.any(inside):
                continue

            z = w0 * z0 + w1 * z1 + w2 * z2
            sub_z = zbuf[miny : maxy + 1, minx : maxx + 1]
            vis = inside & (z > sub_z)
            if not np.any(vis):
                continue

            vy, vx = np.where(vis)
            bw0, bw1, bw2 = w0[vy, vx], w1[vy, vx], w2[vy, vx]
            u_c = np.mod(bw0 * uv[i0, 0] + bw1 * uv[i1, 0] + bw2 * uv[i2, 0], 1.0)
            v_c = np.mod(bw0 * uv[i0, 1] + bw1 * uv[i1, 1] + bw2 * uv[i2, 1], 1.0)
            tx = np.clip((u_c * (tw - 1)).astype(np.int32), 0, tw - 1)
            ty = np.clip((v_c * (th - 1)).astype(np.int32), 0, th - 1)
            sampled = tex[ty, tx]
            opaque = sampled[:, 3] > 24
            if not np.any(opaque):
                continue
            ovy, ovx = vy[opaque], vx[opaque]
            sub_z[ovy, ovx] = z[ovy, ovx]
            img[miny + ovy, minx + ovx] = sampled[opaque]

    pil = Image.fromarray(img, mode="RGBA")
    # Tight crop non-transparent bounding box and fit cleanly into out_size x out_size
    bbox = pil.getbbox()
    if bbox:
        cropped = pil.crop(bbox)
        cw, ch = cropped.size
        pad_target = int(out_size * 0.90)
        ratio = min(pad_target / max(cw, 1), pad_target / max(ch, 1))
        nw, nh = max(1, int(round(cw * ratio))), max(1, int(round(ch * ratio)))
        resized = cropped.resize((nw, nh), Image.Resampling.LANCZOS)
        canvas = Image.new("RGBA", (out_size, out_size), (0, 0, 0, 0))
        canvas.paste(resized, ((out_size - nw) // 2, (out_size - nh) // 2), resized)
        return canvas
    return pil.resize((out_size, out_size), Image.Resampling.LANCZOS)


def main():
    parser = argparse.ArgumentParser(description="生成云顶赛季棋子俯视造型静态模板仓")
    parser.add_argument("--season", default="2026.S19", help="目标赛季目录名")
    parser.add_argument("--set-num", type=int, default=19, help="modelviewer set 编号")
    parser.add_argument("--size", type=int, default=96, help="输出 PNG 边长")
    parser.add_argument("--workers", type=int, default=10, help="并发下载渲染线程数")
    parser.add_argument("--force", action="store_true", help="强制覆盖已存在的预置 PNG")
    args = parser.parse_args()

    repo_root = Path(__file__).resolve().parent.parent
    season_dir = repo_root / "data" / "seasons" / args.season
    champs_path = season_dir / "static" / "champions.json"
    sprites_dir = season_dir / "sprites"
    sprites_dir.mkdir(parents=True, exist_ok=True)

    if not champs_path.exists():
        print(f"未找到 {champs_path}", file=sys.stderr)
        sys.exit(1)

    champs = json.loads(champs_path.read_text(encoding="utf-8"))
    html = http_get("https://modelviewer.lol/tft?lang=zh-CN").decode(
        "utf-8", errors="ignore"
    )
    prefix = f"tft{args.set_num}_"
    set_slug = f"set{args.set_num}"
    unit_ids = sorted(set(re.findall(rf"{prefix}[a-zA-Z0-9_]+", html)))
    print(f"发现 modelviewer {set_slug} 模型总数: {len(unit_ids)}")

    jobs = []
    for ch in champs:
        cn_name = ch["name"].strip()
        en = ch.get("en_name", "").lower()
        en = re.sub(rf"^da_(?:{args.set_num}_)?", "", en)
        en = re.sub(rf"{args.set_num}(?:_.*)?$", "", en)
        en = EN_NAME_ALIASES.get(en, en)
        cands = [uid for uid in unit_ids if uid.split("_")[1] == en]
        if not cands:
            print(f"[警告] 未找到 {cn_name} ({ch.get('en_name')}) 对应的 3D 模型 ID")
            continue
        for idx, uid in enumerate(cands):
            fname = f"{cn_name}.png" if idx == 0 else f"{cn_name}_alt{idx}.png"
            out_path = sprites_dir / fname
            if out_path.exists() and not args.force:
                continue
            jobs.append((cn_name, uid, out_path))

    print(f"待渲染输出静态模板数: {len(jobs)} -> {sprites_dir}")

    def worker(job):
        cn_name, uid, out_path = job
        im = render_tft_unit(set_slug, uid, out_size=args.size)
        im.save(out_path, format="PNG", optimize=True)
        return cn_name, uid, out_path.name

    ok_cnt = 0
    with concurrent.futures.ThreadPoolExecutor(max_workers=args.workers) as pool:
        futs = {pool.submit(worker, jb): jb for jb in jobs}
        for fut in concurrent.futures.as_completed(futs):
            cn_name, uid, out_path = futs[fut]
            try:
                _, _, saved_name = fut.result()
                ok_cnt += 1
                if ok_cnt % 15 == 0 or ok_cnt == len(jobs):
                    print(f"  [{ok_cnt}/{len(jobs)}] 已生成 {saved_name} ({uid})")
            except Exception as exc:
                print(f"  [失败] {cn_name} ({uid}): {exc}", file=sys.stderr)

    print(f"完成！成功生成 {ok_cnt}/{len(jobs)} 张俯视造型静态模板至 {sprites_dir}")


if __name__ == "__main__":
    main()
