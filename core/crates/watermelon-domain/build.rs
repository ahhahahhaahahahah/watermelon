// The release channel is compiled into the binary with `option_env!`. Cargo
// does not track that macro on its own, so the build script declares the
// variable: changing it must rebuild the crate that embeds the slug.
fn main() {
    println!("cargo:rerun-if-env-changed=WATERMELON_REPOSITORY");
}
