//! Baut den Server neu, wenn sich das eingebettete Frontend ändert.
//! rust-embed liest `frontend/dist` beim Kompilieren; ohne diesen Hinweis
//! bemerkt cargo eine neue Fassung des Frontends nicht.

fn main() {
    println!("cargo:rerun-if-changed=../../frontend/dist");
}
