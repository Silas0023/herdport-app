//! Rebuild HerdPort artwork from the original SVG, using the resvg already
//! compiled by cargo build. No network, system fonts or external artwork.
use resvg::{
    tiny_skia::{Pixmap, Transform},
    usvg,
};
use std::{fs, path::Path};

const SOURCE: &str = include_str!("../../assets/icons/herdport.svg");

fn render(svg: &str, width: u32, height: u32, inset: f32) -> Vec<u8> {
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default()).unwrap();
    let mut pixels = Pixmap::new(width, height).unwrap();
    let [w, h] = [width as f32, height as f32];
    let transform = Transform::from_row(
        w * (1. - 2. * inset) / tree.size().width(),
        0.,
        0.,
        h * (1. - 2. * inset) / tree.size().height(),
        w * inset,
        h * inset,
    );
    resvg::render(&tree, transform, &mut pixels.as_mut());
    pixels.encode_png().unwrap()
}

fn windows() -> Vec<u8> {
    let sizes = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256];
    let mut out = vec![0, 0, 1, 0, sizes.len() as u8, 0];
    let mut data = Vec::new();
    for size in sizes {
        let png = render(SOURCE, size, size, 0.);
        let offset = 6 + sizes.len() * 16 + data.len();
        // A zero width/height denotes the 256 px entry in an ICO directory.
        out.extend([size as u8, size as u8, 0, 0, 1, 0, 32, 0]);
        out.extend((png.len() as u32).to_le_bytes());
        out.extend((offset as u32).to_le_bytes());
        data.extend(png);
    }
    out.extend(data);
    out
}

fn macos() -> Vec<u8> {
    let mut out = b"icns\0\0\0\0".to_vec();
    for (id, size) in [
        ("icp4", 16),
        ("icp5", 32),
        ("icp6", 64),
        ("ic07", 128),
        ("ic08", 256),
        ("ic09", 512),
        ("ic10", 1024),
        ("ic11", 32),
        ("ic12", 64),
        ("ic13", 256),
        ("ic14", 512),
    ] {
        let png = render(SOURCE, size, size, 0.085);
        out.extend(id.as_bytes());
        out.extend((8 + png.len() as u32).to_be_bytes());
        out.extend(png);
    }
    let len = out.len() as u32;
    out[4..8].copy_from_slice(&len.to_be_bytes());
    out
}

// Pixel lettering for the optional retro layout. Keep its original image sizes.
fn wordmark() -> String {
    let letters: [[u8; 7]; 11] = [
        [17, 17, 17, 31, 17, 17, 17],
        [31, 16, 16, 30, 16, 16, 31],
        [30, 17, 17, 30, 20, 18, 17],
        [30, 17, 17, 17, 17, 17, 30],
        [30, 17, 17, 30, 16, 16, 16],
        [14, 17, 17, 17, 17, 17, 14],
        [30, 17, 17, 30, 20, 18, 17],
        [31, 4, 4, 4, 4, 4, 4],
        [0; 7],
        [14, 17, 17, 15, 1, 1, 14],
        [14, 17, 17, 14, 17, 17, 14],
    ];
    let mut path = String::new();
    for (i, rows) in letters.iter().enumerate() {
        for (y, row) in rows.iter().enumerate() {
            for x in 0..5 {
                if row & (16 >> x) != 0 {
                    path.push_str(&format!("M{} {y}h1v1h-1Z", i * 6 + x));
                }
            }
        }
    }
    path
}

fn retro(dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    let name = wordmark();
    let svg = |width: u32, height: u32, body: &str| {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}">{body}</svg>"#
        )
    };
    let banner = svg(
        21,
        110,
        &format!(
            r##"<path fill="#ffffff" transform="translate(4 104) rotate(-90) scale(1.5 2)" d="{name}"/>"##
        ),
    );
    for (file, scale) in [("banner", 1), ("banner@2x", 2)] {
        fs::write(
            dir.join(format!("{file}.png")),
            render(&banner, 21 * scale, 110 * scale, 0.),
        )
        .unwrap();
    }
    let mark = SOURCE
        .split_once('>')
        .unwrap()
        .1
        .trim_end()
        .strip_suffix("</svg>")
        .unwrap();
    for (file, w, h, icon, text) in [
        (
            "about",
            356,
            80,
            "translate(10 8) scale(.5)",
            "translate(84 26) scale(4)",
        ),
        (
            "splash",
            640,
            480,
            "translate(224 78) scale(1.5)",
            "translate(125 305) scale(6)",
        ),
    ] {
        let body = format!(
            r##"<defs><linearGradient id="ocean" x1="0" y1="0" x2=".4" y2="1"><stop stop-color="#17657A"/><stop offset="1" stop-color="#0A1539"/></linearGradient></defs>
          <rect width="{w}" height="{h}" fill="url(#ocean)"/>
          <g transform="{icon}">{mark}</g><path fill="#EDF9FF" transform="{text}" d="{name}"/>"##
        );
        fs::write(
            dir.join(format!("{file}.png")),
            render(&svg(w, h, &body), w, h, 0.),
        )
        .unwrap();
    }
}

fn main() {
    let dir = Path::new("assets/icons");
    assert!(
        dir.join("herdport.svg").is_file(),
        "run from the app repository root"
    );
    fs::write(dir.join("herdport.png"), render(SOURCE, 256, 256, 0.)).unwrap();
    fs::write(dir.join("herdport.ico"), windows()).unwrap();
    fs::write(dir.join("herdport.icns"), macos()).unwrap();
    retro(&dir.join("herdport-98"));
}
