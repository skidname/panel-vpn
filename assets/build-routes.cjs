// node assets/build-routes.cjs <directory of the logo sources listed in routes-NOTICE.txt>
// Use the same padded 80px cells as the country flags, aligned with routes.txt.
const sharp = require('sharp')
const fs = require('node:fs')
const path = require('node:path')
const source = process.argv[2]
const entries = fs.readFileSync(path.join(__dirname, 'routes.txt'), 'utf8')
  .split(/\r?\n/).filter(s => s && !s.startsWith('#')).map(s => s.split('|'))

async function build() {
  const tiles = []
  for (const [i, [id, , , , , bg, color]] of entries.entries()) {
    const left = (i % 16) * 80 + 8
    const top = Math.floor(i / 16) * 80 + 8
    if (!bg) {
      const input = await sharp(path.join(source, id + '.png')).resize(64, 64, {fit:'contain', background:'#0000'}).png().toBuffer()
      tiles.push({input, left, top})
      continue
    }
    const original = color === 'color'
    const svg = fs.readFileSync(path.join(source, id + (original ? '-color' : '') + '.svg'), 'utf8')
    const ink = original ? svg : svg.replace(/currentColor/g, '#' + color).replace('<path ', '<path fill="#' + color + '" ')
    const size = original ? 46 : 42
    const badge = Buffer.from('<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><circle cx="32" cy="32" r="32" fill="#' + bg + '"/></svg>')
    const input = await sharp(Buffer.from(ink), {density:480}).resize(size, size, {fit:'contain', background:'#0000'}).png().toBuffer()
    tiles.push({input:badge,left,top}, {input,left:left+(64-size)/2,top:top+(64-size)/2})
  }
  await sharp({create:{width:1280,height:80*Math.ceil(entries.length/16),channels:4,background:'#0000'}})
    .composite(tiles).png().toFile(path.join(__dirname, 'routes.png'))
}
build().catch(e=>{ console.error(e); process.exitCode = 1 })
