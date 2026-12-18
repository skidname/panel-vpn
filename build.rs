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
    let icons = 32;
    let groups = icons + 16 + count * 8;
    let langs = groups + 24;
    let entries = langs + 24 * images.len();
    let mut data = vec![0; entries + 16 * images.len()];
    data[14] = 2;
    branch(&mut data, 16, 3, icons);
    branch(&mut data, 24, 14, groups);
    data[icons + 14] = count as u8;
    data[groups + 14] = 1;
    let mut relocs = vec![];
    for (i, image) in images.iter().enumerate() {
        let lang = langs + 24 * i;
        let entry = entries + 16 * i;
        if i < count {
            branch(&mut data, icons + 16 + 8 * i, i + 1, lang)
        } else {
            branch(&mut data, groups + 16, 101, lang)
        }
        data[lang + 14] = 1;
        put(&mut data, lang + 20, entry);
        let offset = data.len();
        put(&mut data, entry, offset);
        put(&mut data, entry + 4, image.len());
        data.extend(*image);
        while data.len() % 4 != 0 {
            data.push(0)
        }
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
