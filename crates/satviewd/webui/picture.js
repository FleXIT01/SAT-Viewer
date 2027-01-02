// Improves the picture on a canvas above the video. The first pass smooths the
// comb pattern of interlaced channels (1080i), the second one enlarges the
// picture to the size on screen and sharpens it. Browsers only do a soft
// enlargement and show both half pictures at once.

const VERTEX_SHADER = `
attribute vec2 corner;
uniform float flip;
varying vec2 place;
void main() {
  place = vec2(corner.x, mix(corner.y, 1.0 - corner.y, flip));
  gl_Position = vec4(corner * 2.0 - 1.0, 0.0, 1.0);
}`;

const SMOOTH_SHADER = `
precision highp float;
varying vec2 place;
uniform sampler2D picture;
uniform vec2 size;
uniform float strength;
vec3 row(float offset) { return texture2D(picture, place + vec2(0.0, offset / size.y)).rgb; }
float luma(vec3 color) { return dot(color, vec3(0.3, 0.59, 0.11)); }
void main() {
  vec3 above = row(-1.0);
  vec3 here = row(0.0);
  vec3 below = row(1.0);
  float up = luma(above) - luma(here);
  float down = luma(below) - luma(here);
  // A line that is brighter or darker than both neighbours, while the next lines
  // of its own field match it, belongs to the other moment of a movement.
  float same = abs(luma(row(-2.0)) - luma(here)) + abs(luma(row(2.0)) - luma(here));
  float comb = up * down > 0.0 ? min(abs(up), abs(down)) - 0.5 * same : 0.0;
  vec3 smooth_row = 0.5 * here + 0.25 * (above + below);
  gl_FragColor = vec4(mix(here, smooth_row, strength * smoothstep(0.01, 0.05, comb)), 1.0);
}`;

const ENLARGE_SHADER = `
precision highp float;
varying vec2 place;
uniform sampler2D picture;
uniform vec2 size;
uniform float strength;
vec3 at(vec2 position) { return texture2D(picture, position / size).rgb; }
// Catmull-Rom interpolation with nine linear lookups.
vec3 enlarged(vec2 position) {
  vec2 centre = floor(position - 0.5) + 0.5;
  vec2 f = position - centre;
  vec2 w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
  vec2 w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
  vec2 w2 = f * (0.5 + f * (2.0 - 1.5 * f));
  vec2 w3 = f * f * (-0.5 + 0.5 * f);
  vec2 w12 = w1 + w2;
  vec2 p0 = centre - 1.0;
  vec2 p12 = centre + w2 / w12;
  vec2 p3 = centre + 2.0;
  return at(vec2(p0.x, p0.y)) * w0.x * w0.y + at(vec2(p12.x, p0.y)) * w12.x * w0.y +
    at(vec2(p3.x, p0.y)) * w3.x * w0.y + at(vec2(p0.x, p12.y)) * w0.x * w12.y +
    at(vec2(p12.x, p12.y)) * w12.x * w12.y + at(vec2(p3.x, p12.y)) * w3.x * w12.y +
    at(vec2(p0.x, p3.y)) * w0.x * w3.y + at(vec2(p12.x, p3.y)) * w12.x * w3.y +
    at(vec2(p3.x, p3.y)) * w3.x * w3.y;
}
void main() {
  vec2 position = place * size;
  vec3 colour = enlarged(position);
  vec3 a = at(position + vec2(-1.0, 0.0));
  vec3 b = at(position + vec2(1.0, 0.0));
  vec3 c = at(position + vec2(0.0, -1.0));
  vec3 d = at(position + vec2(0.0, 1.0));
  vec3 here = at(position);
  vec3 sharp = colour + strength * (colour - 0.25 * (a + b + c + d));
  // Staying within the neighbours' range avoids bright and dark seams.
  vec3 low = min(here, min(min(a, b), min(c, d)));
  vec3 high = max(here, max(max(a, b), max(c, d)));
  gl_FragColor = vec4(clamp(sharp, low, high), 1.0);
}`;

const SHARPNESS = 0.6;

const picture = { canvas: null, gl: null, passes: null, source: null, active: false, interlaced: false };

function createPass(gl, fragmentSource) {
  const program = gl.createProgram();
  for (const [type, source] of [
    [gl.VERTEX_SHADER, VERTEX_SHADER],
    [gl.FRAGMENT_SHADER, fragmentSource],
  ]) {
    const shader = gl.createShader(type);
    gl.shaderSource(shader, source);
    gl.compileShader(shader);
    gl.attachShader(program, shader);
  }
  gl.bindAttribLocation(program, 0, "corner");
  gl.linkProgram(program);
  if (!gl.getProgramParameter(program, gl.LINK_STATUS)) throw new Error("WebGL");
  const uniform = (name) => gl.getUniformLocation(program, name);
  return { program, flip: uniform("flip"), size: uniform("size"), strength: uniform("strength") };
}

function createTexture(gl) {
  const texture = gl.createTexture();
  gl.bindTexture(gl.TEXTURE_2D, texture);
  for (const [name, value] of [
    [gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE],
    [gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE],
    [gl.TEXTURE_MIN_FILTER, gl.LINEAR],
    [gl.TEXTURE_MAG_FILTER, gl.LINEAR],
  ]) {
    gl.texParameteri(gl.TEXTURE_2D, name, value);
  }
  return texture;
}

function preparePicture(canvas) {
  // Without a graphics card, the plain video runs more smoothly.
  const gl = canvas.getContext("webgl", {
    alpha: false,
    antialias: false,
    failIfMajorPerformanceCaveat: true,
  });
  if (!gl) return false;
  try {
    picture.passes = [createPass(gl, SMOOTH_SHADER), createPass(gl, ENLARGE_SHADER)];
  } catch (error) {
    return false;
  }
  gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([0, 0, 1, 0, 0, 1, 1, 1]), gl.STATIC_DRAW);
  gl.enableVertexAttribArray(0);
  gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
  picture.videoTexture = createTexture(gl);
  picture.smoothTexture = createTexture(gl);
  picture.buffer = gl.createFramebuffer();
  picture.canvas = canvas;
  picture.gl = gl;
  picture.source = null;
  return true;
}

// `source` is the video, `shown` the size on screen in device pixels.
function paintPicture(source, width, height, shown) {
  const { canvas, gl, passes } = picture;
  const key = `${width}x${height}`;
  if (picture.source !== key) {
    picture.source = key;
    gl.bindTexture(gl.TEXTURE_2D, picture.smoothTexture);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, width, height, 0, gl.RGBA, gl.UNSIGNED_BYTE, null);
    gl.bindFramebuffer(gl.FRAMEBUFFER, picture.buffer);
    gl.framebufferTexture2D(
      gl.FRAMEBUFFER,
      gl.COLOR_ATTACHMENT0,
      gl.TEXTURE_2D,
      picture.smoothTexture,
      0,
    );
  }
  const scale = Math.max(1, Math.min(shown.width / width, shown.height / height));
  const target = [Math.round(width * scale), Math.round(height * scale)];
  if (canvas.width !== target[0] || canvas.height !== target[1]) [canvas.width, canvas.height] = target;

  const draw = (pass, texture, buffer, size, flip, strength) => {
    gl.bindFramebuffer(gl.FRAMEBUFFER, buffer);
    gl.viewport(0, 0, size[0], size[1]);
    gl.useProgram(pass.program);
    gl.bindTexture(gl.TEXTURE_2D, texture);
    gl.uniform1f(pass.flip, flip);
    gl.uniform2f(pass.size, width, height);
    gl.uniform1f(pass.strength, strength);
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
  };
  gl.bindTexture(gl.TEXTURE_2D, picture.videoTexture);
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, source);
  draw(passes[0], picture.videoTexture, picture.buffer, [width, height], 0, picture.interlaced ? 1 : 0);
  draw(passes[1], picture.smoothTexture, null, target, 1, sharpeningWanted() ? SHARPNESS : 0);
}

function sharpeningWanted() {
  return localStorage.getItem("sharpen") !== "0";
}

function drawPicture(video) {
  if (!picture.active) return;
  try {
    if (video.videoWidth) {
      const shown = {
        width: video.clientWidth * devicePixelRatio,
        height: video.clientHeight * devicePixelRatio,
      };
      paintPicture(video, video.videoWidth, video.videoHeight, shown);
      picture.canvas.classList.remove("hidden");
    }
  } catch (error) {
    // The unfiltered video below stays visible.
    stopPicture();
    return;
  }
  video.requestVideoFrameCallback(() => drawPicture(video));
}

function startPicture(video, canvas, interlaced) {
  picture.interlaced = interlaced;
  if (!video.requestVideoFrameCallback || picture.active) return;
  if (!interlaced && !sharpeningWanted()) return;
  if (!picture.gl && !preparePicture(canvas)) return;
  picture.active = true;
  video.requestVideoFrameCallback(() => drawPicture(video));
}

function stopPicture() {
  picture.active = false;
  picture.canvas?.classList.add("hidden");
}
