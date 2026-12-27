use std::{env, fs, path::PathBuf};

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;

fn main() {
    println!("cargo:rerun-if-changed=assets/tray.ico");
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }
    let ico = fs::read("assets/tray.ico").expect("assets/tray.ico");
    let n = u16::from_le_bytes([ico[4], ico[5]]);
    let mut res = vec![0, 0, 0, 0, 32, 0, 0, 0, 0xFF, 0xFF, 0, 0, 0xFF, 0xFF, 0, 0];
    res.extend([0u8; 16]);
    let mut group = vec![0, 0, 1, 0];
    group.extend(n.to_le_bytes());
    for i in 0..n {
        let e = &ico[6 + 16 * i as usize..22 + 16 * i as usize];
        let size = u32::from_le_bytes([e[8], e[9], e[10], e[11]]) as usize;
        let off = u32::from_le_bytes([e[12], e[13], e[14], e[15]]) as usize;
        resource(&mut res, RT_ICON, i + 1, &ico[off..off + size]);
        group.extend(&e[..12]);
        group.extend((i + 1).to_le_bytes());
    }
    resource(&mut res, RT_GROUP_ICON, 1, &group);
    let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("icon.res");
    fs::write(&out, res).unwrap();
    println!("cargo:rustc-link-arg-bins={}", out.display());
}

fn resource(res: &mut Vec<u8>, kind: u16, id: u16, data: &[u8]) {
    res.extend((data.len() as u32).to_le_bytes());
    res.extend(32u32.to_le_bytes());
    for v in [0xFFFF, kind, 0xFFFF, id, 0, 0, 0x1010, 0x0409, 0, 0, 0, 0] {
        res.extend(v.to_le_bytes());
    }
    res.extend(data);
    while !res.len().is_multiple_of(4) {
        res.push(0);
    }
}
