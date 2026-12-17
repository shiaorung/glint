//! The glass shader parses and validates, with no GPU: a mistake in the WGSL would
//! otherwise surface only when the app opens its window.

#[test]
fn the_glass_shader_is_valid_wgsl() {
    let source = include_str!("../src/gpu/glass.wgsl");
    let module = naga::front::wgsl::parse_str(source)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    )
    .validate(&module)
    .unwrap_or_else(|e| panic!("{e:?}"));
}
