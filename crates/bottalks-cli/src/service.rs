pub use bottalks_core::service::{
    install_autostart, is_autostart_installed, open_browser, open_local_html_file,
    uninstall_autostart,
};

#[cfg(test)]
mod tests {
    use bottalks_core::service::{plist_path, xml_escape};

    #[test]
    fn xml_escape_and_plist_path_work() {
        assert_eq!(xml_escape("a&b<c>d"), "a&amp;b&lt;c&gt;d");
        let p = plist_path("com.bottalks");
        assert!(p.to_string_lossy().ends_with("com.bottalks.server.plist"));
    }
}
