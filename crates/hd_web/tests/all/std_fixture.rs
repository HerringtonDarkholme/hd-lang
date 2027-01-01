//! A bundle fixture without enabling the driver's default features.
//! Installs `page.wasm` (`hd_stages::testing::page`) so native `hd_web` tests
//! run the exact same stage as the browser.
use std::sync::{Arc, OnceLock};

pub fn std() -> &'static hd_driver::StandardLibrary {
    static STD: OnceLock<hd_driver::StandardLibrary> = OnceLock::new();
    STD.get_or_init(|| {
        let page = hd_stages::testing::page();
        let _ = hd_driver::selfhost::install(
            Arc::clone(&page.runner),
            page.front,
            &[
                (hd_driver::selfhost::Ported::Driver, page.driver),
                (hd_driver::selfhost::Ported::Opt, page.opt),
                (hd_driver::selfhost::Ported::Code, page.code),
            ],
        );
        let bytes = std::fs::read(hd_driver::DEV_STD_BUNDLE).expect("browser std bundle fixture");
        hd_driver::StandardLibrary::from_bundle(&bytes, hd_driver::BROWSER_STD_HASH)
            .expect("matching browser std bundle fixture")
    })
}
