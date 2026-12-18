// Optional asset update: node assets/build-flags.cjs <unpacked circle-flags v2.9.0>
// Requires sharp. Cargo embeds the checked-in output without Node or network access.
const fs = require('node:fs')
const path = require('node:path')
const sharp = require('sharp')
const dir = process.argv[2]
const load = name => fs.readFileSync(path.join(dir, 'flags', name))
const names = ['ru', 'en'].map(lang => new Intl.DisplayNames(lang, { type: 'region' }))
const codes = fs.readdirSync(path.join(dir, 'flags')).filter(file => /^[a-z]{2}\.svg$/.test(file))
  .map(file => file.slice(0, 2).toUpperCase()).sort()
  .filter(code => !'AC AN CP CQ DG EA FX IC SU TA UK UN XX YU'.split(' ').includes(code))

async function build() {
  if (codes.length !== 251) throw new Error('Expected ISO 3166-1, EU and XK')
  const tiles = []
  for (const [i, code] of codes.entries()) {
    let svg = load(code.toLowerCase() + '.svg')
    // On Windows, links in the source zip can be extracted as plain text.
    if (/^[\w-]+\.svg$/.test(svg)) svg = load(svg.toString())
    const input = await sharp(svg).resize(72, 72).png().toBuffer()
    tiles.push({ input, left: (i % 16) * 80 + 4, top: Math.floor(i / 16) * 80 + 4 })
  }
  await sharp({ create: { width: 1280, height: 1280, channels: 4, background: '#0000' } })
    .composite(tiles).png({ compressionLevel: 9 }).toFile(path.join(__dirname, 'flags.png'))
  const rows = codes.map(code => [code, ...names.map(n => n.of(code))].join('\t'))
  fs.writeFileSync(path.join(__dirname, 'countries.tsv'), rows.join('\n') + '\n')
  fs.copyFileSync(path.join(dir, 'LICENSE.md'), path.join(__dirname, 'circle-flags-LICENSE.md'))
}
build()
