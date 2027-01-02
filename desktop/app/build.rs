fn main() {
    slint_build::compile("ui/main.slint").unwrap();
    // The icon of the .exe itself, in Explorer and the taskbar.
    #[cfg(windows)]
    winresource::WindowsResource::new().set_icon("../package/imd-tv.ico").set("ProductName", "IMD TV").set("FileDescription", "IMD TV").compile().unwrap();
}
