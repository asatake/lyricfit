//! 同梱した辞書（jpreprocess 配布のビルド済み naist-jdic）の MD5 を照合し、`OUT_DIR` に展開する。

use std::error::Error;
use std::path::PathBuf;

const ARCHIVE: &str = "dict/naist-jdic-jpreprocess.tar.gz";
const EXPECTED_MD5: &str = "ec4d403e63de62ad6ae0a3d25b50c9f4";

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo::rerun-if-changed={ARCHIVE}");
    println!("cargo::rerun-if-changed=build.rs");

    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR")?);
    let out_dir = PathBuf::from(std::env::var("OUT_DIR")?);

    let bytes = std::fs::read(manifest_dir.join(ARCHIVE))?;

    let mut context = md5::Context::new();
    context.consume(&bytes);
    let digest = format!("{:x}", context.finalize());
    if digest != EXPECTED_MD5 {
        return Err(format!(
            "辞書アーカイブの MD5 が一致しません: 期待 {EXPECTED_MD5}、実際 {digest}"
        )
        .into());
    }

    let decoder = flate2::read::GzDecoder::new(&bytes[..]);
    tar::Archive::new(decoder).unpack(&out_dir)?;
    Ok(())
}
