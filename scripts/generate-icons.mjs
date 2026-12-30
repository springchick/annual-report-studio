import fs from "node:fs";
import path from "node:path";
import zlib from "node:zlib";

const outDir = path.resolve(process.cwd(), "src-tauri/icons");
fs.mkdirSync(outDir, { recursive: true });

function crc32(buf) {
  let c = 0xffffffff;
  for (let i = 0; i < buf.length; i++) {
    c ^= buf[i];
    for (let k = 0; k < 8; k++) {
      c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    }
  }
  return (c ^ 0xffffffff) >>> 0;
}

function pngChunk(type, data) {
  const typeBuf = Buffer.from(type, "ascii");
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length, 0);
  const crc = Buffer.alloc(4);
  crc.writeUInt32BE(crc32(Buffer.concat([typeBuf, data])), 0);
  return Buffer.concat([len, typeBuf, data, crc]);
}

function encodePng(width, height, rgba) {
  const signature = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 6; // RGBA
  ihdr[10] = 0;
  ihdr[11] = 0;
  ihdr[12] = 0;

  const stride = width * 4;
  const raw = Buffer.alloc((stride + 1) * height);
  for (let y = 0; y < height; y++) {
    raw[y * (stride + 1)] = 0; // filter none
    rgba.copy(raw, y * (stride + 1) + 1, y * stride, (y + 1) * stride);
  }
  const compressed = zlib.deflateSync(raw, { level: 9 });
  return Buffer.concat([
    signature,
    pngChunk("IHDR", ihdr),
    pngChunk("IDAT", compressed),
    pngChunk("IEND", Buffer.alloc(0)),
  ]);
}

function roundedRectDist(x, y, size, r) {
  const half = size / 2;
  const px = Math.abs(x - half) - (half - r);
  const py = Math.abs(y - half) - (half - r);
  return Math.hypot(Math.max(px, 0), Math.max(py, 0)) + Math.min(Math.max(px, py), 0) - r;
}

function renderIconRgba(size) {
  const buf = Buffer.alloc(size * size * 4);
  const pad = size * 0.06;
  const inner = size - pad * 2;
  const radius = size * 0.22;

  // Bars geometry (three ascending financial report bars + accent trend dot)
  const barW = size * 0.13;
  const barGap = size * 0.075;
  const totalBarsW = barW * 3 + barGap * 2;
  const startX = (size - totalBarsW) / 2;
  const baseY = size * 0.74;
  const bars = [
    { x: startX, h: size * 0.22, color: [52, 211, 153] },
    { x: startX + barW + barGap, h: size * 0.34, color: [56, 189, 248] },
    { x: startX + (barW + barGap) * 2, h: size * 0.46, color: [167, 139, 250] },
  ];

  // Crisp line chart accent above bars
  const p1 = { x: bars[0].x + barW / 2, y: baseY - bars[0].h - size * 0.07 };
  const p2 = { x: bars[1].x + barW / 2, y: baseY - bars[1].h - size * 0.07 };
  const p3 = { x: bars[2].x + barW / 2, y: baseY - bars[2].h - size * 0.07 };

  function distToSeg(px, py, a, b) {
    const dx = b.x - a.x;
    const dy = b.y - a.y;
    const t = Math.max(0, Math.min(1, ((px - a.x) * dx + (py - a.y) * dy) / (dx * dx + dy * dy)));
    return Math.hypot(px - (a.x + t * dx), py - (a.y + t * dy));
  }

  for (let y = 0; y < size; y++) {
    for (let x = 0; x < size; x++) {
      const idx = (y * size + x) * 4;
      const d = roundedRectDist(x + 0.5, y + 0.5, inner + pad * 2 - pad * 2, radius);
      const sd = roundedRectDist(x + 0.5 - pad, y + 0.5 - pad, inner, radius);
      void d;
      if (sd > 1.0) {
        buf[idx + 3] = 0;
        continue;
      }
      const alphaBg = Math.max(0, Math.min(1, 0.5 - sd));

      // Obsidian gradient background
      const gy = y / size;
      let r = Math.round(14 + (1 - gy) * 14);
      let g = Math.round(16 + (1 - gy) * 16);
      let b = Math.round(24 + (1 - gy) * 20);

      // Subtle emerald top glow
      const glow = Math.max(0, 1 - Math.hypot((x - size * 0.5) / (size * 0.6), (y - size * 0.15) / (size * 0.45)));
      r += Math.round(glow * 12);
      g += Math.round(glow * 42);
      b += Math.round(glow * 34);

      // Subtle border highlight
      if (sd > -Math.max(1.2, size * 0.018)) {
        r = Math.min(255, r + 48);
        g = Math.min(255, g + 60);
        b = Math.min(255, b + 62);
      }

      // Draw bars
      for (const bar of bars) {
        const top = baseY - bar.h;
        if (x >= bar.x && x <= bar.x + barW && y >= top && y <= baseY) {
          const br = size * 0.032;
          const bx = Math.abs(x + 0.5 - (bar.x + barW / 2)) - (barW / 2 - br);
          const by = Math.abs(y + 0.5 - (top + bar.h / 2)) - (bar.h / 2 - br);
          const bd = Math.hypot(Math.max(bx, 0), Math.max(by, 0)) + Math.min(Math.max(bx, by), 0) - br;
          if (bd <= 0.6) {
            const blend = Math.max(0, Math.min(1, 0.5 - bd));
            const shade = 0.78 + 0.22 * (1 - (y - top) / bar.h);
            r = Math.round(r * (1 - blend) + bar.color[0] * shade * blend);
            g = Math.round(g * (1 - blend) + bar.color[1] * shade * blend);
            b = Math.round(b * (1 - blend) + bar.color[2] * shade * blend);
          }
        }
      }

      // Draw baseline
      const baseH = Math.max(1.2, size * 0.016);
      if (x >= startX - barGap * 0.5 && x <= startX + totalBarsW + barGap * 0.5 && Math.abs(y + 0.5 - baseY) <= baseH) {
        r = Math.round(r * 0.4 + 220 * 0.6);
        g = Math.round(g * 0.4 + 224 * 0.6);
        b = Math.round(b * 0.4 + 235 * 0.6);
      }

      // Draw trend line
      const lineW = Math.max(1.4, size * 0.022);
      const ld = Math.min(distToSeg(x + 0.5, y + 0.5, p1, p2), distToSeg(x + 0.5, y + 0.5, p2, p3));
      if (ld <= lineW) {
        const blend = Math.max(0, Math.min(1, (lineW - ld) / 1.2 + 0.2));
        r = Math.round(r * (1 - blend) + 244 * blend);
        g = Math.round(g * (1 - blend) + 244 * blend);
        b = Math.round(b * (1 - blend) + 246 * blend);
      }

      // Draw nodes
      const dotR = Math.max(2.0, size * 0.032);
      for (const p of [p1, p2, p3]) {
        const dd = Math.hypot(x + 0.5 - p.x, y + 0.5 - p.y);
        if (dd <= dotR) {
          r = 52;
          g = 211;
          b = 153;
        }
      }

      buf[idx] = Math.max(0, Math.min(255, r));
      buf[idx + 1] = Math.max(0, Math.min(255, g));
      buf[idx + 2] = Math.max(0, Math.min(255, b));
      buf[idx + 3] = Math.round(alphaBg * 255);
    }
  }
  return buf;
}

function buildIco(pngEntries) {
  const header = Buffer.alloc(6);
  header.writeUInt16LE(0, 0);
  header.writeUInt16LE(1, 2); // icon type
  header.writeUInt16LE(pngEntries.length, 4);

  let offset = 6 + pngEntries.length * 16;
  const dirEntries = [];
  const dataBlocks = [];
  for (const { size, data } of pngEntries) {
    const entry = Buffer.alloc(16);
    entry[0] = size >= 256 ? 0 : size;
    entry[1] = size >= 256 ? 0 : size;
    entry[2] = 0;
    entry[3] = 0;
    entry.writeUInt16LE(1, 4); // planes
    entry.writeUInt16LE(32, 6); // bpp
    entry.writeUInt32LE(data.length, 8);
    entry.writeUInt32LE(offset, 12);
    offset += data.length;
    dirEntries.push(entry);
    dataBlocks.push(data);
  }
  return Buffer.concat([header, ...dirEntries, ...dataBlocks]);
}

const sizes = [32, 64, 128, 256];
const pngBySize = {};
for (const s of sizes) {
  pngBySize[s] = encodePng(s, s, renderIconRgba(s));
}

fs.writeFileSync(path.join(outDir, "32x32.png"), pngBySize[32]);
fs.writeFileSync(path.join(outDir, "128x128.png"), pngBySize[128]);
fs.writeFileSync(path.join(outDir, "128x128@2x.png"), pngBySize[256]);
fs.writeFileSync(path.join(outDir, "icon.png"), pngBySize[256]);
fs.writeFileSync(
  path.join(outDir, "icon.ico"),
  buildIco(sizes.map((s) => ({ size: s, data: pngBySize[s] }))),
);

console.log("[ok] Generated Tauri icons in", outDir);
