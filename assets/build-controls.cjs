// Regenerate with node assets/build-controls.cjs <unpacked @fluentui/svg-icons package>.
// Keep the order in sync with src/chrome.rs. No network or SVG parser at runtime.
const fs = require('node:fs')
const path = require('node:path')
const sharp = require('sharp')
const root = process.argv[2]
const pkg = JSON.parse(fs.readFileSync(path.join(root, 'package.json'), 'utf8'))
if (pkg.name !== '@fluentui/svg-icons' || pkg.version !== '1.1.348') throw Error('Expected @fluentui/svg-icons 1.1.348')
const read = name => fs.readFileSync(path.join(root, 'icons', name + '.svg'), 'utf8')
// Solid silhouettes on a 16px grid. The sun and crescent have matching optical weight.
const solid = path => '<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16"><path fill-rule="evenodd" d="' + path + '"/></svg>'
const rays = Array.from({length:8},(_,i) =>
  '<rect x="6.95" y="0.55" width="2.1" height="4.65" rx="1.05" transform="rotate(' + i*45 + ' 8 8)"/>'
).join('')
const sun = '<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16"><circle cx="8" cy="8" r="4.69"/>' + rays + '</svg>'
function inset(svg, pad) {
  return svg.replace('viewBox="0 0 16 16"', 'viewBox="' + [pad,pad,16-2*pad,16-2*pad].join(' ') + '"')
}
const icons = [
  // Keep the rounded tips inside the same 8px square as the minimize glyph.
  '<svg xmlns="http://www.w3.org/2000/svg" width="12" height="12" viewBox="0 0 12 12"><path d="M2.6 2.6L9.4 9.4M9.4 2.6L2.6 9.4" stroke="#000" stroke-width="1.2" stroke-linecap="round"/></svg>',
  read('subtract_12_regular'),
  inset(read('full_screen_maximize_16_filled').replace('<path', '<path stroke="#000" stroke-width=".58"'), 0.25),
  inset(read('full_screen_minimize_16_filled').replace('<path', '<path stroke="#000" stroke-width=".72"'), -0.55),
  solid('M4 2.7H12Q14.5 2.7 14.5 5.2V10.8Q14.5 13.3 12 13.3H4Q1.5 13.3 1.5 10.8V5.2Q1.5 2.7 4 2.7Z M3.7 6.1A.8.8 0 0 1 4.8 5L7.2 7.4Q7.8 8 7.2 8.6L4.8 11A.8.8 0 0 1 3.7 9.9L5.6 8Z M8.7 9.6H11.9A.8.8 0 0 1 11.9 11.2H8.7A.8.8 0 0 1 8.7 9.6Z'),
  solid('M6.5 1.65Q7.4 1.43 7.04 2.36A5.36 5.36 0 0 0 13.67 9.05Q14.63 8.7 14.38 9.68A6.59 6.59 0 1 1 6.5 1.65Z'),
  inset(sun, -1.08),
  inset(read('settings_16_filled'), 0.72),
  inset(read('directions_16_filled'), -1.08),
  inset(read('pause_circle_16_filled'), -0.63),
  inset(read('play_circle_16_filled'), -0.63),
  read('delete_16_filled'),
  inset(read('gauge_16_filled'), -0.62),
  inset(read('arrow_clockwise_16_filled').replace('<path', '<path stroke="#000" stroke-width=".58"'), 0.26),
  inset(read('arrow_import_16_filled').replace('<path', '<path stroke="#000" stroke-width=".56"'), -0.28),
  read('desktop_arrow_down_16_filled'),
  inset(read('shield_checkmark_16_filled'), -0.23),
  inset(read('arrow_sync_circle_16_filled'), -0.62),
  inset(read('sparkle_16_filled').replace('<path', '<path stroke="#000" stroke-width=".46"'), 0.35),
  inset(read('cube_16_filled'), -0.62),
  inset(read('history_16_filled').replace('<path', '<path stroke="#000" stroke-width=".4"'), 0.32),
  read('globe_16_filled'),
  read('chat_multiple_16_filled'),
  read('apps_16_filled'),
  read('folder_16_filled'),
  read('checkmark_circle_16_filled')
]
async function build() {
  const buffers = []
  for (const svg of icons) {
    for (let size = 6; size <= 48; size++) {
      // Integrate an 8x8 grid per output pixel. No sharpening halos or
      // scaling of an already rasterized icon at fractional monitor DPIs.
      const factor = 8
      const side = size * factor
      const source = svg.replace(/width="\d+"/, 'width="' + side + '"').replace(/height="\d+"/, 'height="' + side + '"')
      const coverage = await sharp(Buffer.from(source)).ensureAlpha().extractChannel('alpha').raw().toBuffer()
      if (coverage.length !== side * side) throw Error('Unexpected raster size')
      const alpha = Buffer.alloc(size * size)
      for (let y = 0; y < size; y++) {
        for (let x = 0; x < size; x++) {
          let sum = 0
          for (let dy = 0; dy < factor; dy++) {
            const start = (y * factor + dy) * side + x * factor
            for (let dx = 0; dx < factor; dx++) sum += coverage[start + dx]
          }
          alpha[y * size + x] = Math.round(sum / (factor * factor))
        }
      }
      buffers.push(alpha)
    }
  }
  fs.writeFileSync(path.join(__dirname, 'controls.bin'), Buffer.concat(buffers))
}
build()
