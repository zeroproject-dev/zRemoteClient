use resvg::{tiny_skia, usvg};
use std::{env, fs, path::PathBuf};

#[path = "build/desktop.rs"]
mod desktop;

// Render the original paths at each requested size. Both Iced and ICO expect
// straight RGBA, while tiny-skia stores premultiplied pixels.
fn render(tree: &usvg::Tree, side: u32) -> Vec<u8> {
    let mut image = tiny_skia::Pixmap::new(side, side).unwrap();
    let scale = side as f32 / tree.size().width();
    let transform = tiny_skia::Transform::from_scale(scale, scale);
    resvg::render(tree, transform, &mut image.as_mut());
    image
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let p = pixel.demultiply();
            [p.red(), p.green(), p.blue(), p.alpha()]
        })
        .collect()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-changed=build/desktop.rs");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let tree = desktop::generate(&out)?;
    fs::write(out.join("window.rgba"), render(&tree, 128))?;

    if env::var("CARGO_CFG_TARGET_OS")? == "windows" {
        let mut icons = ico::IconDir::new(ico::ResourceType::Icon);
        for side in [16, 20, 24, 32, 40, 48, 64, 96, 128, 256] {
            let image = ico::IconImage::from_rgba_data(side, side, render(&tree, side));
            icons.add_entry(ico::IconDirEntry::encode(&image)?);
        }
        icons.write(fs::File::create(out.join("zremoteclient.ico"))?)?;
        println!("cargo:rerun-if-changed=assets/windows.rc");
        embed_resource::compile("assets/windows.rc", embed_resource::NONE).manifest_required()?;
    }
    Ok(())
}
