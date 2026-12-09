//! The Swift bindings generator, at the library's own UniFFI version, which
//! apps/ios/scripts/build-rust.sh runs on the Mac (27 MOB-191).

fn main() {
    uniffi::uniffi_bindgen_swift();
}
