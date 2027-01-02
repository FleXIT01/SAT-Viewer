"use strict";

// node --test crates/satviewd/webui/tests

const assert = require("node:assert");
const { readFileSync } = require("node:fs");
const { join } = require("node:path");
const test = require("node:test");
const vm = require("node:vm");

const source = readFileSync(join(__dirname, "../text.js"), "utf8");
const { Teletext, teletextSubtitle, DvbSubtitles, HAMMING, REVERSED } = vm.runInThisContext(
  `(() => { ${source}\nreturn { Teletext, teletextSubtitle, DvbSubtitles, HAMMING, REVERSED }; })()`,
);

const code = (value) => {
  const matches = [...HAMMING.keys()].filter((byte) => HAMMING[byte] === value);
  // The correct code word is the one whose neighbours all have this value.
  return matches.find((byte) => [0, 1, 2, 3, 4, 5, 6, 7].every((bit) => HAMMING[byte ^ (1 << bit)] === value));
};

function unit(magazine, row, body) {
  const address = (magazine & 7) | (row << 3);
  const line = [code(address & 15), code(address >> 4), ...body];
  while (line.length < 42) line.push(0x20);
  return [0x03, 44, 0xe7, 0xe4, ...line.map((byte) => REVERSED[byte])];
}

const header = (magazine, page, control = [0, 0, 0, 0, 0, 8]) =>
  unit(magazine, 0, [page % 10, Math.floor(page / 10), ...control].map(code));

test("repairs one wrong bit", () => {
  for (let value = 0; value < 16; value += 1) {
    assert.equal(HAMMING[code(value)], value);
    assert.equal(HAMMING[code(value) ^ 16], value);
  }
  // Known code words of the standard.
  assert.deepEqual([0x15, 0x02, 0x49, 0x5e, 0x64, 0xea].map((byte) => HAMMING[byte]), [0, 1, 2, 3, 4, 15]);
});

test("reads a subtitle page with umlauts and colours", () => {
  const teletext = new Teletext();
  const pages = [];
  teletext.onPage = (page) => pages.push(page);
  const text = [0x0b, 0x0b, ..."Gr}~e, "].map((sign) => (typeof sign === "string" ? sign.charCodeAt(0) : sign));
  const line = [...text, 0x03, ..."Hans".split("").map((sign) => sign.charCodeAt(0)), 0x0a, 0x0a];
  const data = [0x10, ...header(7, 77, [0, 8, 0, 8, 0, 8]), ...unit(7, 22, line), ...header(7, 77, [0, 8, 0, 8, 0, 8])];
  teletext.push(Uint8Array.from(data), 12.5);
  assert.equal(pages.length, 1);
  assert.deepEqual([pages[0].number, pages[0].time, pages[0].subtitle], [777, 12.5, true]);
  const lines = teletextSubtitle(pages[0]);
  assert.deepEqual(JSON.parse(JSON.stringify(lines)), [
    [
      { text: "Grüße,  ", colour: "#ffffff" },
      { text: "Hans", colour: "#ffff30" },
    ],
  ]);
});

test("draws a DVB subtitle and clears it", () => {
  const segment = (type, body) => [0x0f, type, 0, 1, 0, body.length, ...body];
  // Four pixels of colour 5, then a run of 12 in colour 2.
  const line = [0x11, 0x55, 0x55, 0x0e, 0x32, 0x00, 0xf0];
  const data = Uint8Array.from([
    0x20,
    0,
    ...segment(0x14, [0, 0x07, 0x7f, 0x04, 0x37]),
    ...segment(0x10, [5, 0x08, 3, 0, 0, 100, 3, 0xe8]),
    ...segment(0x11, [3, 0x00, 0, 20, 0, 2, 0x28, 1, 0, 0, 0, 9, 0, 2, 0, 0]),
    ...segment(0x12, [1, 0, 5, 0x41, 235, 128, 128, 0]),
    ...segment(0x13, [0, 9, 0, 0, line.length, 0, line.length, ...line, ...line]),
    ...segment(0x80, []),
    0xff,
  ]);
  const subtitles = new DvbSubtitles(1);
  const { size, pictures } = subtitles.push(data);
  assert.deepEqual([...size], [1920, 1080]);
  const [{ x, y, width, rgba }] = pictures;
  assert.deepEqual([x, y, width], [100, 1000, 20]);
  const pixel = (column, row) => [...rgba.subarray((row * 20 + column) * 4, (row * 20 + column) * 4 + 4)];
  assert.deepEqual([pixel(1, 0), pixel(2, 0), pixel(5, 1)], [[0, 0, 0, 0], [255, 255, 255, 255], [255, 255, 255, 255]]);
  assert.deepEqual([pixel(6, 1), pixel(17, 1), pixel(18, 1)], [[32, 32, 32, 255], [32, 32, 32, 255], [0, 0, 0, 0]]);
  const empty = subtitles.push(Uint8Array.from([0x20, 0, ...segment(0x10, [5, 0x00]), 0xff]));
  assert.equal(empty.pictures.length, 0);
});
