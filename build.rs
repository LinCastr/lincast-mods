fn main() {
    let config = slint_build::CompilerConfiguration::new()
        .with_bundled_translations("lang")
        .with_default_translation_context(slint_build::DefaultTranslationContext::None);
    slint_build::compile_with_config("ui/app.slint", config).expect("ui/app.slint");
    println!("cargo:rerun-if-changed=lang");
    // `tr!` reads the translations when it is compiled: a change in them has to compile it again.
    let stamp = std::fs::read_dir("lang").into_iter().flatten().flatten().filter_map(|e| std::fs::metadata(e.path().join("LC_MESSAGES/messages.po")).ok()?.modified().ok());
    println!("cargo:rustc-env=LINCAST_LANG_STAMP={stamp:?}", stamp = stamp.max());
}
