//! iOS/iPadOS entry point, packaged by the Xcode project in `platforms/ios`.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    pocketdev_mobile::run()
}
