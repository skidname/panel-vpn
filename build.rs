use std::{env, fs, path::PathBuf};
fn u32_at(src: &[u8], pos: usize) -> u32 {
    u32::from_le_bytes(src[pos..pos + 4].try_into().unwrap())
}
fn put(data: &mut [u8], pos: usize, n: usize) {
    data[pos..pos + 4].copy_from_slice(&(n as u32).to_le_bytes())
}
fn branch(data: &mut [u8], pos: usize, id: usize, child: usize) {
    put(data, pos, id);
    put(data, pos + 4, 0x80000000 | child)
}
fn align(data: &mut Vec<u8>) {
    while data.len() % 4 != 0 {
        data.push(0)
    }
}
fn wide(value: &str) -> Vec<u8> {
    value
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}
fn version_block(name: &str, text: bool, value: &[u8], children: Vec<Vec<u8>>) -> Vec<u8> {
    let len = if text { value.len() / 2 } else { value.len() };
    let mut data = vec![0, 0];
    data.extend((len as u16).to_le_bytes());
    data.extend(u16::from(text).to_le_bytes());
    data.extend(wide(name));
    align(&mut data);
    data.extend(value);
    for child in children {
        align(&mut data);
        data.extend(child);
    }
    let size = u16::try_from(data.len()).unwrap();
    data[..2].copy_from_slice(&size.to_le_bytes());
    data
}
fn version_info() -> Vec<u8> {
    let version = env!("CARGO_PKG_VERSION");
    let major = env!("CARGO_PKG_VERSION_MAJOR").parse::<u32>().unwrap();
    let minor = env!("CARGO_PKG_VERSION_MINOR").parse::<u32>().unwrap();
    let patch = env!("CARGO_PKG_VERSION_PATCH").parse::<u32>().unwrap();
    let ms = (major << 16) | minor;
    let ls = patch << 16;
    let fixed = [
        0xfeef04bd, 0x10000, ms, ls, ms, ls, 0x3f, 0, 0x40004, 1, 0, 0, 0,
    ]
    .into_iter()
    .flat_map(u32::to_le_bytes)
    .collect::<Vec<_>>();
    let strings = [
        ("FileDescription", "Panel"),
        ("ProductName", "Panel"),
        ("CompanyName", "skidname"),
        ("InternalName", "Panel"),
        ("OriginalFilename", "Panel.exe"),
        ("FileVersion", version),
        ("ProductVersion", version),
    ]
    .into_iter()
    .map(|(key, value)| version_block(key, true, &wide(value), vec![]))
    .collect();
    let table = version_block("040904B0", true, &[], strings);
    let translation = version_block("Translation", false, &[0x09, 0x04, 0xb0, 0x04], vec![]);
    let strings = version_block("StringFileInfo", true, &[], vec![table]);
    let variables = version_block("VarFileInfo", true, &[], vec![translation]);
    version_block("VS_VERSION_INFO", false, &fixed, vec![strings, variables])
}
fn main() {
    println!("cargo:rerun-if-changed=panel.ico");
    let icon = include_bytes!("panel.ico");
    let count = u16::from_le_bytes([icon[4], icon[5]]) as usize;
    let mut group = icon[..6].to_vec();
    let mut images = Vec::new();
    for i in 0..count {
        let pos = 6 + 16 * i;
        let size = u32_at(icon, pos + 8) as usize;
        let start = u32_at(icon, pos + 12) as usize;
        group.extend(&icon[pos..pos + 12]);
        group.extend(((i + 1) as u16).to_le_bytes());
        images.push(&icon[start..start + size]);
    }
    images.push(&group);
    let version = version_info();
    images.push(&version);
    // Common Controls v6 enables native edit cue banners, even while the field is focused.
    images.push(include_bytes!("panel.manifest"));
    println!("cargo:rerun-if-changed=panel.manifest");
    let icons = 48;
    let groups = icons + 16 + count * 8;
    let versions = groups + 24;
    let manifests = versions + 24;
    let langs = manifests + 24;
    let entries = langs + 24 * images.len();
    let mut data = vec![0; entries + 16 * images.len()];
    data[14] = 4;
    branch(&mut data, 16, 3, icons);
    branch(&mut data, 24, 14, groups);
    branch(&mut data, 32, 16, versions);
    branch(&mut data, 40, 24, manifests);
    data[manifests + 14] = 1;
    data[versions + 14] = 1;
    data[icons + 14] = count as u8;
    data[groups + 14] = 1;
    let mut relocs = vec![];
    for (i, image) in images.iter().enumerate() {
        let lang = langs + 24 * i;
        let entry = entries + 16 * i;
        if i < count {
            branch(&mut data, icons + 16 + 8 * i, i + 1, lang)
        } else if i == count {
            branch(&mut data, groups + 16, 101, lang)
        } else if i == count + 1 {
            branch(&mut data, versions + 16, 1, lang)
        } else {
            branch(&mut data, manifests + 16, 1, lang)
        }
        data[lang + 14] = 1;
        put(&mut data, lang + 20, entry);
        let offset = data.len();
        put(&mut data, entry, offset);
        put(&mut data, entry + 4, image.len());
        data.extend(*image);
        align(&mut data);
        relocs.extend((entry as u32).to_le_bytes());
        relocs.extend(0u32.to_le_bytes());
        relocs.extend(3u16.to_le_bytes());
    }
    let mut obj = vec![0; 60];
    obj[..4].copy_from_slice(&[0x64, 0x86, 1, 0]);
    put(&mut obj, 8, 60 + data.len() + relocs.len());
    put(&mut obj, 12, 1);
    obj[20..25].copy_from_slice(b".rsrc");
    put(&mut obj, 36, data.len());
    put(&mut obj, 40, 60);
    put(&mut obj, 44, 60 + data.len());
    put(&mut obj, 52, images.len());
    put(&mut obj, 56, 0x40300040);
    obj.extend(data);
    obj.extend(relocs);
    obj.extend(b".rsrc\0\0\0");
    obj.extend(0u32.to_le_bytes());
    obj.extend([1, 0, 0, 0, 3, 0]);
    obj.extend(4u32.to_le_bytes());
    let file = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("panel.res.obj");
    fs::write(&file, obj).unwrap();
    println!("cargo:rustc-link-arg={}", file.display());
}
