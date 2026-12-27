//! Translate the Cargo package metadata for each desktop platform.
use resvg::usvg;
use std::{env, fs, path::Path};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

pub fn generate(out: &Path) -> Result<usvg::Tree> {
    let manifest: toml::Table = toml::from_str(&fs::read_to_string("Cargo.toml")?)?;
    let desktop = &manifest["package"]["metadata"]["desktop"];
    let field = |key: &str| {
        desktop[key]
            .as_str()
            .expect("Expected desktop metadata string")
    };
    let id = field("identifier");
    let product = field("product-name");
    let brand = field("brand");
    let icon = field("icon");
    println!("cargo:rerun-if-changed={icon}");
    let svg = fs::read(icon)?;
    let logo = usvg::Tree::from_data(&svg, &usvg::Options::default())?;
    fs::write(out.join("icon.svg"), svg)?;
    let description = field("file-description");
    let dizt = field("dizt-project");
    let year = desktop["copyright-year"]
        .as_integer()
        .ok_or("Invalid copyright year")?;
    let copyright = format!("© {year} {brand}");
    let binary = env::var("CARGO_PKG_NAME")?;
    let version = env::var("CARGO_PKG_VERSION")?;
    let repo = env::var("CARGO_PKG_REPOSITORY")?;
    let github = repo
        .strip_prefix("https://github.com/")
        .ok_or("Expected a GitHub repository")?;
    let component =
        |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    assert!(id.len() <= 128 && id.contains('.') && id.split('.').all(component));
    assert!(component(product) && component(&binary));
    for path in [github, dizt] {
        assert!(path.split('/').count() == 2 && path.split('/').all(component));
    }
    for (key, value) in [
        ("IDENTIFIER", id),
        ("PRODUCT", product),
        ("BRAND", brand),
        ("GITHUB", github),
        ("DIZT", dizt),
    ] {
        assert!(!value.contains(['\r', '\n']));
        println!("cargo:rustc-env=ZRC_{key}={value}");
    }
    let [major, minor, patch] = ["MAJOR", "MINOR", "PATCH"].map(|part| {
        env::var(format!("CARGO_PKG_VERSION_{part}"))
            .unwrap()
            .parse::<u16>()
            .expect("Version component exceeds Windows VERSIONINFO range")
    });
    let numeric = format!("{major}.{minor}.{patch}");
    match env::var("CARGO_CFG_TARGET_OS")?.as_str() {
        "windows" => {
            let prerelease = !env::var("CARGO_PKG_VERSION_PRE")?.is_empty();
            let flags = u8::from(env::var("DEBUG")? == "true") | (u8::from(prerelease) << 1);
            let mut header = format!(
                "#define ZRC_VERSION_NUM {major},{minor},{patch},0\n#define ZRC_FLAGS {flags}\n"
            );
            for (key, value) in [
                ("PRODUCT", product),
                ("BRAND", brand),
                ("COPYRIGHT", &copyright),
                ("DESCRIPTION", description),
                ("IDENTIFIER", id),
                ("BINARY", &binary),
                ("EXE", &format!("{product}.exe")),
                ("VERSION", &version),
                ("FILE_VERSION", &format!("{numeric}.0")),
            ] {
                assert!(!value.contains(['"', '\\', '\n', '\r']));
                header.push_str(&format!("#define ZRC_{key} \"{value}\\0\"\n"));
            }
            fs::write(out.join("desktop.h"), header)?;
        }
        "macos" => {
            let plist = format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
    <key>CFBundleIdentifier</key><string>{id}</string>
    <key>CFBundleExecutable</key><string>{binary}</string>
    <key>CFBundleName</key><string>{product}</string>
    <key>CFBundleDisplayName</key><string>{product}</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleIconFile</key><string>AppIcon.icns</string>
    <key>CFBundleShortVersionString</key><string>{numeric}</string>
    <key>CFBundleVersion</key><string>{numeric}</string>
    <key>NSHumanReadableCopyright</key><string>{}</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>NSMicrophoneUsageDescription</key><string>{product} uses the microphone for remote sessions when you enable microphone sharing.</string>
    <key>LSApplicationCategoryType</key><string>public.app-category.utilities</string>
</dict>
</plist>
"#,
                xml(&copyright)
            );
            let info = out.join("Info.plist");
            fs::write(&info, plist)?;
            // Give unbundled Cargo builds the same identity as the staged app.
            println!(
                "cargo:rustc-link-arg-bin={binary}=-Wl,-sectcreate,__TEXT,__info_plist,{}",
                info.display()
            );
            mac_icon(out, &logo)?;
        }
        "linux" => {
            let comment = env::var("CARGO_PKG_DESCRIPTION")?;
            let entry = format!(
                "[Desktop Entry]\nType=Application\nName={product}\nComment={comment}\n\
                Exec={binary} %f\nIcon={id}\nStartupWMClass={id}\nTerminal=false\n\
                Categories=Network;RemoteAccess;\nX-AppVersion={version}\nX-AppVendor={brand}\nX-AppCopyright={copyright}\n"
            );
            fs::write(out.join(format!("{id}.desktop")), entry)?;
        }
        _ => {}
    }
    Ok(logo)
}

// Modern ICNS entries contain complete PNGs. Render each from the original SVG.
fn mac_icon(out: &Path, logo: &usvg::Tree) -> Result<()> {
    let mut icon = b"icns\0\0\0\0".to_vec();
    for (kind, size) in [
        (b"icp4", 16),
        (b"icp5", 32),
        (b"icp6", 64),
        (b"ic07", 128),
        (b"ic08", 256),
        (b"ic09", 512),
        (b"ic10", 1024),
    ] {
        let mut data = Vec::new();
        let mut encoder = png::Encoder::new(&mut data, size, size);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()?
            .write_image_data(&super::render(logo, size))?;
        icon.extend(kind);
        icon.extend(((data.len() + 8) as u32).to_be_bytes());
        icon.extend(data);
    }
    let length = icon.len() as u32;
    icon[4..8].copy_from_slice(&length.to_be_bytes());
    fs::write(out.join("AppIcon.icns"), icon)?;
    Ok(())
}
