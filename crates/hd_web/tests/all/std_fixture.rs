//! A bundle fixture without enabling the driver's default features.
use std::sync::OnceLock;

pub fn std() -> &'static hd_driver::StandardLibrary {
    static STD: OnceLock<hd_driver::StandardLibrary> = OnceLock::new();
    STD.get_or_init(|| {
        let bytes = std::fs::read(hd_driver::DEV_STD_BUNDLE).expect("browser std bundle fixture");
        hd_driver::StandardLibrary::from_bundle(&bytes, hd_driver::BROWSER_STD_HASH)
            .expect("matching browser std bundle fixture")
    })
}
