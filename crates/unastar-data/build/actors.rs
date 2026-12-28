use std::path::Path;
use unastar_packs::actor;
use unastar_rules::filter::FilterRegistry;

pub fn write(pack: &Path, out: &Path) {
    let schema_dir = pack
        .parent()
        .expect("behavior_pack parent")
        .join("metadata/json_schemas/server/entity");
    println!("cargo:rerun-if-changed={}", schema_dir.display());
    let schema_files = actor::component_schema_files(&schema_dir).expect("actor component schemas");
    for input in &schema_files {
        println!("cargo:rerun-if-changed={}", input.display());
    }
    crate::component_defaults::write(&schema_files, out);
    let mut parser = actor::ActorParser::from_schemas(
        FilterRegistry::vanilla(),
        schema_files.iter().map(|input| {
            let bytes = std::fs::read(input).unwrap_or_else(|e| panic!("{}: {e}", input.display()));
            unastar_packs::json::parse(&input.display().to_string(), &bytes)
        }),
    )
    .expect("actor parser registry");
    let version = parser.schema_version();
    let document_schema = schema_dir
        .join(format!("{}.{}.{}", version[0], version[1], version[2]))
        .join("ActorDocument.json");
    println!("cargo:rerun-if-changed={}", document_schema.display());
    let bytes = std::fs::read(&document_schema).expect("reading actor document schema");
    parser
        .register_document_schema(
            unastar_packs::json::parse(&document_schema.display().to_string(), &bytes)
                .expect("actor document schema JSON"),
        )
        .expect("actor document fields");
    let legacy_form = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("data/upstream/mojang/entity_forms/entity_component_definitions.form.json");
    println!("cargo:rerun-if-changed={}", legacy_form.display());
    let legacy_bytes = std::fs::read(&legacy_form).expect("reading legacy component form");
    parser
        .register_form(
            unastar_packs::json::parse(&legacy_form.display().to_string(), &legacy_bytes)
                .expect("legacy component form JSON"),
        )
        .expect("legacy component registrations");
    let registry = parser.to_schema();
    let names = registry["properties"]
        .as_object()
        .expect("actor component registry properties")
        .keys()
        .cloned()
        .collect();
    let forms = legacy_form.parent().expect("legacy form directory");
    crate::actor_components::write(&schema_files, forms, &names, out);
}
