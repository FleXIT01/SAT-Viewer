"use strict";

// Decodes teletext (ETS 300 706) and DVB subtitles (EN 300 743).

const REVERSED = Uint8Array.from({ length: 256 }, (_, value) => {
  let out = 0;
  for (let bit = 0; bit < 8; bit += 1) if (value & (1 << bit)) out |= 128 >> bit;
  return out;
});

// Four data bits are protected by four others. One wrong bit can be repaired.
const HAMMING = new Int8Array(256).fill(-1);
for (let value = 0; value < 16; value += 1) {
  const [a, b, c, d] = [0, 1, 2, 3].map((bit) => (value >> bit) & 1);
  const first = [1 ^ a ^ c ^ d, a, 1 ^ a ^ b ^ d, b, 1 ^ a ^ b ^ c, c];
  const parity = first.reduce((sum, bit) => sum ^ bit, 1 ^ d);
  const code = [...first, parity, d].reduce((sum, bit, index) => sum | (bit << index), 0);
  HAMMING[code] = value;
  for (let bit = 0; bit < 8; bit += 1) HAMMING[code ^ (1 << bit)] = value;
}

// Replacements for 13 places of the character set, by language.
const NATIONAL_PLACES = [0x23, 0x24, 0x40, 0x5b, 0x5c, 0x5d, 0x5e, 0x5f, 0x60, 0x7b, 0x7c, 0x7d, 0x7e];
const NATIONAL = [
  "£$@←½→↑#—¼‖¾÷", // English
  "éïàëêùî#èâôûç", // French
  "#¤ÉÄÖÅÜ_éäöåü", // Swedish
  "#ůčťžýířéáěúš", // Czech
  "#$§ÄÖÜ^_°äöüß", // German
  "ç$¡áéíóú¿üñèà", // Spanish
  "£$é°ç→↑#ùàòèì", // Italian
  "#$@[\\]^_`{|}~",
].map((signs) => [...signs]);

const TELETEXT_COLOURS = ["#000000", "#ff3b30", "#30e030", "#ffff30", "#4060ff", "#ff40ff", "#30ffff", "#ffffff"];

class Teletext {
  constructor() {
    this.pages = new Map();
    // The page being received in each magazine.
    this.open = new Map();
    this.onPage = () => {};
  }

  push(data, time) {
    for (let at = 1; at + 46 <= data.length; at += 2 + data[at + 1]) {
      const isText = data[at] === 0x02 || data[at] === 0x03;
      if (isText && data[at + 1] === 44) {
        this.line(Uint8Array.from(data.subarray(at + 4, at + 46), (byte) => REVERSED[byte]), time);
      }
    }
  }

  line(bytes, time) {
    const [low, high] = [HAMMING[bytes[0]], HAMMING[bytes[1]]];
    if (low < 0 || high < 0) return;
    const magazine = low & 7 || 8;
    const row = (low >> 3) | (high << 1);
    if (row === 0) {
      this.header(magazine, bytes, time);
      return;
    }
    const page = this.open.get(magazine);
    if (!page) return;
    if (row <= 24) page.rows[row] = bytes.slice(2);
    if (row === 27 && HAMMING[bytes[2]] === 0) page.links = this.links(magazine, bytes);
  }

  links(magazine, bytes) {
    const links = [];
    for (let index = 0; index < 4; index += 1) {
      const code = [0, 1, 3, 5].map((offset) => HAMMING[bytes[3 + index * 6 + offset]]);
      const [units, tens, second, fourth] = code;
      const other = (second >> 3) | ((fourth >> 2) << 1);
      const valid = code.every((value) => value >= 0) && units < 10 && tens < 10;
      links.push(valid ? (((magazine & 7) ^ other) || 8) * 100 + tens * 10 + units : null);
    }
    return links;
  }

  header(magazine, bytes, time) {
    const code = Array.from(bytes.subarray(2, 10), (byte) => HAMMING[byte]);
    if (code.some((value) => value < 0)) return;
    const [units, tens, s1, s2, s3, s4, , control] = code;
    // In serial transmission, every header ends the page before it.
    if (control & 1) for (const other of [...this.open.keys()]) this.finish(other);
    else this.finish(magazine);
    if (units > 9 || tens > 9) return;
    const number = magazine * 100 + tens * 10 + units;
    const subpage = s1 | ((s2 & 7) << 4) | (s3 << 8) | ((s4 & 3) << 12);
    const before = this.pages.get(number)?.get(subpage);
    const erase = Boolean(s2 & 8);
    const page = {
      number,
      subpage,
      time,
      subtitle: Boolean(s4 & 8),
      national: (control >> 1) & 7,
      rows: before && !erase ? [...before.rows] : [],
      links: before?.links || [],
    };
    page.rows[0] = bytes.slice(2);
    page.rows[0].fill(0x20, 0, 8);
    this.open.set(magazine, page);
  }

  finish(magazine) {
    const page = this.open.get(magazine);
    if (!page) return;
    this.open.delete(magazine);
    if (!this.pages.has(page.number)) this.pages.set(page.number, new Map());
    const subpages = this.pages.get(page.number);
    subpages.delete(page.subpage);
    subpages.set(page.subpage, page);
    this.onPage(page);
  }
}

// Turns a row into cells with sign, colours and mosaic.
function teletextRow(page, row) {
  const bytes = page.rows[row];
  if (!bytes) return null;
  const signs = NATIONAL[page.national];
  let [colour, background, mosaic, separated, double, concealed, boxed, hold] = [7, 0, false, false, false, false, false, false];
  let held = 0x20;
  const cells = [];
  for (let column = 0; column < 40; column += 1) {
    const code = bytes[column] & 0x7f;
    if (code >= 0x20) {
      const isMosaic = mosaic && (code & 0x20) !== 0;
      if (isMosaic) held = code;
      const place = NATIONAL_PLACES.indexOf(code);
      const sign = isMosaic ? " " : code === 0x7f ? "■" : place >= 0 ? signs[place] : String.fromCharCode(code);
      cells.push({ sign: concealed ? " " : sign, mosaic: isMosaic && !concealed ? code : 0, separated, colour, background, double, boxed });
      continue;
    }
    // These take effect at once, the others from the next sign on.
    if (code === 0x0c) double = false;
    if (code === 0x18) concealed = true;
    if (code === 0x19) separated = false;
    if (code === 0x1a) separated = true;
    if (code === 0x1c) background = 0;
    if (code === 0x1d) background = colour;
    if (code === 0x1e) hold = true;
    cells.push({ sign: " ", mosaic: hold && mosaic ? held : 0, separated, colour, background, double, boxed });
    if (code < 0x08 || (code >= 0x10 && code < 0x18)) {
      colour = code & 7;
      mosaic = code >= 0x10;
      concealed = false;
      if (!mosaic) held = 0x20;
    }
    if (code === 0x0a) boxed = false;
    if (code === 0x0b) boxed = true;
    if (code === 0x0d) double = true;
    if (code === 0x1f) hold = false;
  }
  return cells;
}

// The text in the boxes of a subtitle page, as lines of coloured parts.
function teletextSubtitle(page) {
  const lines = [];
  for (let row = 1; row < 24; row += 1) {
    const parts = [];
    for (const cell of teletextRow(page, row) || []) {
      if (!cell.boxed) continue;
      const colour = TELETEXT_COLOURS[cell.colour];
      if (parts.length && parts.at(-1).colour === colour) parts.at(-1).text += cell.sign;
      else parts.push({ text: cell.sign, colour });
    }
    const text = parts.map((part) => part.text).join("");
    if (!text.trim()) continue;
    parts[0].text = parts[0].text.trimStart();
    parts.at(-1).text = parts.at(-1).text.trimEnd();
    lines.push(parts.filter((part) => part.text));
  }
  return lines;
}

const CELL_WIDTH = 15;
const CELL_HEIGHT = 24;

function drawTeletext(canvas, page) {
  canvas.width = 40 * CELL_WIDTH;
  canvas.height = 25 * CELL_HEIGHT;
  const context = canvas.getContext("2d");
  context.fillStyle = TELETEXT_COLOURS[0];
  context.fillRect(0, 0, canvas.width, canvas.height);
  context.textBaseline = "middle";
  context.textAlign = "center";
  context.font = `${CELL_HEIGHT - 4}px monospace`;
  let covered = false;
  for (let row = 0; row < 25; row += 1) {
    // The lower half of double height hides the next row.
    const cells = covered ? null : teletextRow(page, row);
    covered = Boolean(cells?.some((cell) => cell.double));
    if (!cells) continue;
    if (row === 0) [...`  ${page.number}`].forEach((sign, index) => (cells[index].sign = sign));
    cells.forEach((cell, column) => {
      const [x, y] = [column * CELL_WIDTH, row * CELL_HEIGHT];
      const rows = covered ? 2 : 1;
      context.fillStyle = TELETEXT_COLOURS[cell.background];
      context.fillRect(x, y, CELL_WIDTH, CELL_HEIGHT * rows);
      context.fillStyle = TELETEXT_COLOURS[cell.colour];
      const height = cell.double ? 2 : 1;
      if (cell.mosaic) {
        const bits = (cell.mosaic & 0x1f) | ((cell.mosaic & 0x40) >> 1);
        const [width, tall, gap] = [CELL_WIDTH / 2, (CELL_HEIGHT * height) / 3, cell.separated ? 2 : 0];
        for (let bit = 0; bit < 6; bit += 1) {
          if (!(bits & (1 << bit))) continue;
          context.fillRect(x + (bit % 2) * width, y + Math.floor(bit / 2) * tall, width - gap, tall - gap);
        }
      } else if (cell.sign !== " ") {
        context.save();
        context.translate(x + CELL_WIDTH / 2, y + (CELL_HEIGHT * height) / 2);
        context.scale(1, height);
        context.fillText(cell.sign, 0, 1);
        context.restore();
      }
    });
  }
}

class Bits {
  constructor(data) {
    this.data = data;
    this.at = 0;
  }

  read(count) {
    let value = 0;
    for (let index = 0; index < count; index += 1, this.at += 1) {
      value = value * 2 + (((this.data[this.at >> 3] ?? 0) >> (7 - (this.at & 7))) & 1);
    }
    return value;
  }

  get ended() {
    return this.at >= this.data.length * 8;
  }
}

// One run of equal pixels as [length, colour], or null at the end.
const PIXEL_RUNS = {
  0x10(bits) {
    const colour = bits.read(2);
    if (colour) return [1, colour];
    if (bits.read(1)) return [bits.read(3) + 3, bits.read(2)];
    if (bits.read(1)) return [1, 0];
    const kind = bits.read(2);
    if (kind === 0) return null;
    if (kind === 1) return [2, 0];
    return [kind === 2 ? bits.read(4) + 12 : bits.read(8) + 29, bits.read(2)];
  },
  0x11(bits) {
    const colour = bits.read(4);
    if (colour) return [1, colour];
    if (!bits.read(1)) {
      const length = bits.read(3);
      return length ? [length + 2, 0] : null;
    }
    if (!bits.read(1)) return [bits.read(2) + 4, bits.read(4)];
    const kind = bits.read(2);
    if (kind < 2) return [kind + 1, 0];
    return [kind === 2 ? bits.read(4) + 9 : bits.read(8) + 25, bits.read(4)];
  },
  0x12(bits) {
    const colour = bits.read(8);
    if (colour) return [1, colour];
    const isColoured = bits.read(1);
    const length = bits.read(7);
    if (isColoured) return [length, bits.read(8)];
    return length ? [length, 0] : null;
  },
};

class DvbSubtitles {
  constructor(page) {
    this.page = page;
    this.regions = new Map();
    this.cluts = new Map();
    this.objects = new Map();
    this.size = [720, 576];
    this.shown = [];
  }

  // Returns the pictures to show from now on, or null if nothing changes.
  push(data) {
    if (data[0] !== 0x20) return null;
    let changed = false;
    for (let at = 2; at + 6 <= data.length && data[at] === 0x0f; ) {
      const view = new DataView(data.buffer, data.byteOffset + at);
      const length = view.getUint16(4);
      const body = data.subarray(at + 6, at + 6 + length);
      if (body.length < length) break;
      if (view.getUint16(2) === this.page) changed = this.segment(data[at + 1], body) || changed;
      at += 6 + length;
    }
    return changed ? this.draw() : null;
  }

  segment(type, body) {
    const word = (at) => (body[at] << 8) | body[at + 1];
    switch (type) {
      case 0x10: {
        // A new epoch starts without the old definitions.
        if ((body[1] >> 2) & 3) {
          this.regions.clear();
          this.cluts.clear();
          this.objects.clear();
        }
        this.timeout = body[0];
        this.shown = [];
        for (let at = 2; at + 6 <= body.length; at += 6) this.shown.push({ id: body[at], x: word(at + 2), y: word(at + 4) });
        return true;
      }
      case 0x11: {
        const region = { width: word(2), height: word(4), clut: body[7], objects: [] };
        const depth = (body[6] >> 2) & 7;
        const fill = [0, (body[9] >> 2) & 3, body[9] >> 4, body[8]][depth];
        region.fill = body[1] & 8 ? fill : 0;
        for (let at = 10; at + 6 <= body.length; ) {
          region.objects.push({ id: word(at), x: word(at + 2) & 0xfff, y: word(at + 4) & 0xfff });
          at += [1, 2].includes(body[at + 2] >> 6) ? 8 : 6;
        }
        this.regions.set(body[0], region);
        return true;
      }
      case 0x12: {
        const clut = this.cluts.get(body[0]) || new Map();
        for (let at = 2; at + 4 <= body.length; ) {
          const [entry, flags] = [body[at], body[at + 1]];
          let [y, cr, cb, t] = body.subarray(at + 2, at + 6);
          if (flags & 1) {
            at += 6;
          } else {
            const value = word(at + 2);
            [y, cr, cb, t] = [(value >> 10) << 2, ((value >> 6) & 15) << 4, ((value >> 2) & 15) << 4, (value & 3) * 85];
            at += 4;
          }
          const clamp = (colour) => Math.max(0, Math.min(255, Math.round(colour)));
          const luma = 1.164 * (y - 16);
          const rgb = [luma + 1.596 * (cr - 128), luma - 0.813 * (cr - 128) - 0.391 * (cb - 128), luma + 2.018 * (cb - 128)];
          clut.set(entry, [...rgb.map(clamp), y === 0 ? 0 : 255 - t]);
        }
        this.cluts.set(body[0], clut);
        return true;
      }
      case 0x13: {
        if ((body[2] >> 2) & 3) return false;
        const top = word(3);
        const bottom = word(5);
        const fields = [body.slice(7, 7 + top), body.slice(7 + top, 7 + top + bottom)];
        this.objects.set(word(0), { fields: bottom ? fields : [fields[0], fields[0]], transparentOne: Boolean(body[2] & 2) });
        return true;
      }
      case 0x14:
        this.size = [word(1) + 1, word(3) + 1];
        return false;
      default:
        return false;
    }
  }

  drawObject(pixels, region, { id, x, y }) {
    const object = this.objects.get(id);
    object?.fields.forEach((data, field) => {
      let [column, line] = [x, y + field];
      for (let at = 0; at < data.length; ) {
        const type = data[at];
        at += 1;
        if (type === 0xf0) {
          column = x;
          line += 2;
        } else if (type in PIXEL_RUNS) {
          const bits = new Bits(data.subarray(at));
          for (let run; !bits.ended && (run = PIXEL_RUNS[type](bits)); ) {
            const [length, colour] = run;
            const end = Math.min(column + length, region.width);
            if (line < region.height && !(object.transparentOne && colour === 1)) {
              pixels.fill(colour, line * region.width + column, line * region.width + Math.max(end, column));
            }
            column += length;
          }
          at += Math.ceil(bits.at / 8);
        } else {
          // Tables that convert between colour depths have a fixed size.
          at += { 0x20: 2, 0x21: 4, 0x22: 16 }[type] ?? data.length;
        }
      }
    });
  }

  draw() {
    const pictures = [];
    for (const { id, x, y } of this.shown) {
      const region = this.regions.get(id);
      if (!region || region.width * region.height > 4e6) continue;
      const pixels = new Uint8Array(region.width * region.height).fill(region.fill);
      for (const object of region.objects) this.drawObject(pixels, region, object);
      const clut = this.cluts.get(region.clut);
      const rgba = new Uint8ClampedArray(pixels.length * 4);
      pixels.forEach((colour, index) => {
        rgba.set(clut?.get(colour) || (colour ? [colour * 16, colour * 16, colour * 16, 255] : [0, 0, 0, 0]), index * 4);
      });
      pictures.push({ x, y, width: region.width, height: region.height, rgba });
    }
    return { size: this.size, pictures, timeout: this.timeout };
  }
}
