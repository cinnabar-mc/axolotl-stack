#[path = "loopback.rs"]
mod loopback;

/// Creates an offline void server on a free HTTP and UDP port.
pub fn write_config(directory: &std::path::Path) {
    let address = loopback::address();
    let config = format!(
        r#"
[server]
bind_address = "{address}"
online_mode = false

[world.generator]
kind = "void_spawn_platform"
platform_radius_chunks = 1
"#
    );
    std::fs::write(directory.join("unastar.toml"), config).unwrap();
}
