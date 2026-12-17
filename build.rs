#[path = "res/resources.rs"]
mod resources;

fn main() {
    let root = std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap());
    resources::embed(&root.join("res"), "GearBar");
}
