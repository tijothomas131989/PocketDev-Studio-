//! iOS/iPadOS entry point, packaged by the Xcode project in `platforms/ios`.
fn main() -> Result<(), slint::PlatformError> {
    pocketdev_mobile::run()
}
