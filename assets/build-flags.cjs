// Regenerate the local flag atlas with sharp and an unpacked emoji-datasource-apple@16.0.0.
const fs = require('node:fs')
const path = require('node:path')
const sharp = require('sharp')
const dir = process.argv[2]
const pkg = JSON.parse(fs.readFileSync(path.join(dir, 'package.json'), 'utf8'))
if (pkg.name !== 'emoji-datasource-apple' || pkg.version !== '16.0.0') throw Error('Unexpected artwork version')
const codes = fs.readFileSync(path.join(__dirname,'countries.tsv'),'utf8').trim().split(/\r?\n/).map(row => row.slice(0,2))

async function build() {
  if (codes.length !== 251) throw new Error('Expected ISO 3166-1, EU and XK')
  const tiles = []
  for (const [i, code] of codes.entries()) {
    const id = [...code].map(c => (0x1f1e6 + c.charCodeAt(0) - 65).toString(16)).join('-')
    const input = fs.readFileSync(path.join(dir, 'img', 'apple', '64', id+'.png'))
    tiles.push({ input, left: (i % 16) * 80 + 8, top: Math.floor(i / 16) * 80 + 8 })
  }
  await sharp({ create: { width: 1280, height: 1280, channels: 4, background: '#0000' } })
    .composite(tiles).png({ compressionLevel: 9 }).toFile(path.join(__dirname, 'flags.png'))
  const source = fs.readFileSync(path.join(dir, 'LICENSE'),'utf8')
  fs.writeFileSync(path.join(__dirname,'emoji-NOTICE.txt'),
    'Apple emoji artwork © Apple Inc.\nThe supplier does not license these images for commercial usage.\n' +
    'Source: https://github.com/iamcal/emoji-data#image-sets (emoji-datasource-apple 16.0.0)\n\n' + source)
}
build()
