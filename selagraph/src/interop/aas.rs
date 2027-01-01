//! The AAS JSON surface (Asset Administration Shell JSON serialization, IDTA
//! 02004 metamodel and IDTA 02099-1 JSON serialization; Extension 2,
//! *Document surfaces*).
//!
//! [`parse`] reads an AAS environment JSON object (`assetAdministrationShells`,
//! `submodels`, `conceptDescriptions`) or a single shell, submodel or concept
//! description into an `aas.environment` document carrying
//! `aas.asset-administration-shell`, `aas.submodel`,
//! `aas.submodel-element`-family and `aas.concept-description` nodes: each
//! element keeps its `idShort`, `modelType`, `valueType`, `semanticId`,
//! `category`, value children (submodel element collections and lists,
//! multi-language strings) and its language strings.
//!
//! [`write()`] projects an `aas.environment` document back to IDTA 02099-1 JSON
//! (rebuilding the shell, submodel, submodel elements and concept
//! descriptions from their typed nodes, with opaque `extra-*` slots restored
//! to JSON), and projects any other model graph to an AAS environment: one
//! shell referencing one submodel whose submodel elements are built from the
//! document's sections (SubmodelElementCollection), paragraphs (Property),
//! figures (File) and other blocks (SubmodelElementCollection or Property).
//!
//! Survives a round trip of an `aas.environment`: the environment arrays, the
//! shell (id, idShort, asset information, submodel references), the submodel
//! (id, idShort, kind, semanticId, elements), each submodel element with its
//! model type, idShort, category, semanticId, value type, scalar or
//! multi-language or nested value, range bounds, file content type and value,
//! and the concept descriptions with their embedded data specification
//! content. JSON fields the mapping does not name are carried opaquely in
//! `extra-<field>` slots so the round trip preserves them; they are not
//! interpreted (documented as opaque, not typed).
//!
//! Reported as a loss: converting a generic Selagraph document to AAS flattens
//! sections/blocks to submodel elements (a table's structure to a string
//! Property, a code block's language/title, a figure's metadata, a node type
//! that is mapped to a collection, a Selagraph identifier that had to be
//! sanitized to an AAS idShort, and every inline construct to its text); each
//! names its path. An unknown `aas.*` node or a slot with no AAS mapping in an
//! `aas.environment` document is also reported.

use serde_json::{json, Map, Value as Json};

use crate::core::{child_path, Document, Node, Value};
use crate::interop::ast::{Block, SurfaceDoc};
use crate::interop::inline;
use crate::interop::support::{content_text, sel_inline_to_plain, slot_text, value_text};
use crate::projections::Loss;

// --- import -----------------------------------------------------------------

/// Read an AAS environment JSON document into the surface document model.
pub fn parse(source: &str) -> Result<SurfaceDoc, String> {
    let root: Json =
        serde_json::from_str(source).map_err(|error| format!("the AAS JSON reads: {error}"))?;
    let object = root
        .as_object()
        .ok_or_else(|| "the AAS document is not a JSON object".to_string())?;
    let is_environment = [
        "assetAdministrationShells",
        "submodels",
        "conceptDescriptions",
    ]
    .iter()
    .any(|key| object.contains_key(*key));
    if !is_environment {
        match object.get("modelType").and_then(Json::as_str) {
            Some("AssetAdministrationShell" | "Submodel" | "ConceptDescription") => {}
            _ => {
                return Err(
                    "the JSON is not an IDTA AAS environment: no assetAdministrationShells, submodels or conceptDescriptions"
                        .to_string(),
                )
            }
        }
    }
    let mut doc = SurfaceDoc {
        root_type: Some("aas.environment".to_string()),
        ..SurfaceDoc::default()
    };
    doc.prefixes.push((
        "xs".to_string(),
        "http://www.w3.org/2001/XMLSchema#".to_string(),
    ));
    doc.prefixes.push((
        "xsd".to_string(),
        "http://www.w3.org/2001/XMLSchema#".to_string(),
    ));
    let mut losses = Vec::new();
    let empty_shells = Vec::new();
    let empty_submodels = Vec::new();
    let empty_concepts = Vec::new();
    let shells = object
        .get("assetAdministrationShells")
        .and_then(Json::as_array)
        .unwrap_or(&empty_shells);
    if !is_environment {
        if object.get("modelType").and_then(Json::as_str) == Some("AssetAdministrationShell") {
            doc.blocks.push(import_shell(object, 0, &mut losses));
        } else if object.get("modelType").and_then(Json::as_str) == Some("Submodel") {
            doc.blocks.push(import_submodel(object, 0, &mut losses));
        } else {
            doc.blocks
                .push(import_concept_description(object, 0, &mut losses));
        }
        doc.losses.extend(losses);
        return Ok(doc);
    }
    for (index, shell) in shells.iter().enumerate() {
        let Some(shell) = shell.as_object() else {
            losses.push(Loss {
                path: format!("aas.assetAdministrationShells[{index}]"),
                reason: "the shell entry is not a JSON object; it is skipped".to_string(),
            });
            continue;
        };
        doc.blocks.push(import_shell(shell, index, &mut losses));
    }
    let submodels = object
        .get("submodels")
        .and_then(Json::as_array)
        .unwrap_or(&empty_submodels);
    for (index, submodel) in submodels.iter().enumerate() {
        let Some(submodel) = submodel.as_object() else {
            losses.push(Loss {
                path: format!("aas.submodels[{index}]"),
                reason: "the submodel entry is not a JSON object; it is skipped".to_string(),
            });
            continue;
        };
        doc.blocks
            .push(import_submodel(submodel, index, &mut losses));
    }
    let concepts = object
        .get("conceptDescriptions")
        .and_then(Json::as_array)
        .unwrap_or(&empty_concepts);
    for (index, concept) in concepts.iter().enumerate() {
        let Some(concept) = concept.as_object() else {
            losses.push(Loss {
                path: format!("aas.conceptDescriptions[{index}]"),
                reason: "the concept description entry is not a JSON object; it is skipped"
                    .to_string(),
            });
            continue;
        };
        doc.blocks
            .push(import_concept_description(concept, index, &mut losses));
    }
    for key in object.keys() {
        if !matches!(
            key.as_str(),
            "assetAdministrationShells" | "submodels" | "conceptDescriptions"
        ) {
            losses.push(Loss {
                path: format!("aas.{key}"),
                reason: format!(
                    "the AAS environment key `{key}` has no mapping; it is not carried"
                ),
            });
        }
    }
    doc.losses.extend(losses);
    Ok(doc)
}

fn text_title(text: &str) -> String {
    inline::quote_sel_string(text)
}

fn json_string(value: Option<&Json>) -> Option<String> {
    value.and_then(Json::as_str).map(str::to_string)
}

fn preserve_extras(
    object: &Map<String, Json>,
    handled: &[&str],
    slots: &mut Vec<(String, String)>,
) {
    for (key, value) in object {
        if handled.contains(&key.as_str()) || value.is_null() {
            continue;
        }
        slots.push((
            format!("extra-{}", field_slot(key)),
            inline::quote_sel_string(&value.to_string()),
        ));
    }
}

fn field_slot(key: &str) -> String {
    let mut out = String::new();
    for character in key.chars() {
        if character.is_ascii_uppercase() {
            out.push('-');
            out.push(character.to_ascii_lowercase());
        } else {
            out.push(character);
        }
    }
    out
}

/// Read the typed AAS `administration` fields (IDTA 02004 AdministrativeInformation)
/// into slots: `version`, `revision`, `creator` and `template-id`; any other
/// administration field is reported as a loss rather than carried opaquely.
fn import_administration(
    object: &Map<String, Json>,
    slots: &mut Vec<(String, String)>,
    losses: &mut Vec<Loss>,
    path: &str,
) {
    let Some(admin) = object.get("administration").and_then(Json::as_object) else {
        return;
    };
    for (field, slot) in [
        ("version", "version"),
        ("revision", "revision"),
        ("creator", "creator"),
        ("templateId", "template-id"),
    ] {
        if let Some(value) = admin.get(field) {
            if let Some(text) = value_text_json(value) {
                slots.push((slot.to_string(), inline::quote_sel_string(&text)));
            } else {
                slots.push((
                    slot.to_string(),
                    inline::quote_sel_string(&value.to_string()),
                ));
            }
        }
    }
    for key in admin.keys() {
        if !matches!(
            key.as_str(),
            "version" | "revision" | "creator" | "templateId"
        ) {
            losses.push(Loss {
                path: format!("{path}.administration.{key}"),
                reason: format!(
                    "the AAS administration field `{key}` has no typed slot; it is not carried"
                ),
            });
        }
    }
}

/// Write the typed `administration` object from its slots, and report any
/// carried `administration-*` loss.
fn write_administration(
    node: &Node,
    object: &mut Map<String, Json>,
    path: &str,
    losses: &mut Vec<Loss>,
) {
    let mut admin = Map::new();
    for (slot, key) in [
        ("version", "version"),
        ("revision", "revision"),
        ("creator", "creator"),
        ("template-id", "templateId"),
    ] {
        if let Some(value) = slot_text(node, slot) {
            let json = match serde_json::from_str::<Json>(&value) {
                Ok(parsed) if slot == "creator" => parsed,
                _ => Json::String(value),
            };
            admin.insert(key.to_string(), json);
        }
    }
    if !admin.is_empty() {
        object.insert("administration".to_string(), Json::Object(admin));
    }
    let _ = (path, losses);
}

/// Read the typed `qualifiers` array into `aas.qualifier` child blocks.
fn import_qualifiers(
    object: &Map<String, Json>,
    blocks: &mut Vec<Block>,
    path: &str,
    losses: &mut Vec<Loss>,
) {
    let Some(qualifiers) = object.get("qualifiers").and_then(Json::as_array) else {
        return;
    };
    for (index, qualifier) in qualifiers.iter().enumerate() {
        let Some(qualifier) = qualifier.as_object() else {
            losses.push(Loss {
                path: format!("{path}.qualifiers[{index}]"),
                reason: "the AAS qualifier is not a JSON object; it is skipped".to_string(),
            });
            continue;
        };
        let mut slots = Vec::new();
        for (field, slot) in [
            ("type", "qualifier-type"),
            ("valueType", "value-type"),
            ("value", "value"),
            ("kind", "kind"),
            ("semanticId", "semantic-id"),
            ("valueId", "value-id"),
        ] {
            if let Some(value) = qualifier.get(field) {
                if let Some(text) = value_text_json(value) {
                    slots.push((slot.to_string(), inline::quote_sel_string(&text)));
                } else {
                    slots.push((
                        slot.to_string(),
                        inline::quote_sel_string(&value.to_string()),
                    ));
                }
            }
        }
        for key in qualifier.keys() {
            if !matches!(
                key.as_str(),
                "type" | "valueType" | "value" | "kind" | "semanticId" | "valueId"
            ) {
                losses.push(Loss {
                    path: format!("{path}.qualifiers[{index}].{key}"),
                    reason: format!(
                        "the AAS qualifier field `{key}` has no typed slot; it is not carried"
                    ),
                });
            }
        }
        blocks.push(Block::Typed {
            type_value: "aas.qualifier".to_string(),
            id: None,
            title: Some(text_title(
                qualifier
                    .get("type")
                    .and_then(Json::as_str)
                    .unwrap_or("Qualifier"),
            )),
            slots,
            blocks: Vec::new(),
        });
    }
}

/// Write the `aas.qualifier` children of a node as a JSON `qualifiers` array.
fn export_qualifiers(
    node: &Node,
    object: &mut Map<String, Json>,
    path: &str,
    losses: &mut Vec<Loss>,
) {
    let mut qualifiers = Vec::new();
    for value in &node.content {
        let Value::Node(child) = value else { continue };
        if child.type_value != "aas.qualifier" {
            continue;
        }
        let mut qualifier = Map::new();
        for (slot, field) in [
            ("qualifier-type", "type"),
            ("value-type", "valueType"),
            ("value", "value"),
            ("kind", "kind"),
            ("semantic-id", "semanticId"),
            ("value-id", "valueId"),
        ] {
            if let Some(text) = slot_text(child, slot) {
                let json = if matches!(slot, "semantic-id" | "value-id") {
                    serde_json::from_str::<Json>(&text).unwrap_or(Json::String(text))
                } else {
                    Json::String(text)
                };
                qualifier.insert(field.to_string(), json);
            }
        }
        for slot in child.slots.keys() {
            if !matches!(
                slot.as_str(),
                "qualifier-type"
                    | "value-type"
                    | "value"
                    | "kind"
                    | "semantic-id"
                    | "value-id"
                    | "title"
            ) {
                losses.push(Loss {
                    path: format!("{path}.qualifiers.{slot}"),
                    reason: format!("the aas.qualifier slot `{slot}` is not carried"),
                });
            }
        }
        if !qualifier.is_empty() {
            qualifiers.push(Json::Object(qualifier));
        }
    }
    if !qualifiers.is_empty() {
        object.insert("qualifiers".to_string(), Json::Array(qualifiers));
    }
}

fn import_shell(shell: &Map<String, Json>, _index: usize, losses: &mut Vec<Loss>) -> Block {
    let id_short = json_string(shell.get("idShort")).unwrap_or_else(|| "Shell".to_string());
    let mut slots = Vec::new();
    if let Some(id) = json_string(shell.get("id")) {
        slots.push(("aas-id".to_string(), inline::quote_sel_string(&id)));
    }
    if let Some(id_short) = json_string(shell.get("idShort")) {
        slots.push(("id-short".to_string(), inline::quote_sel_string(&id_short)));
    }
    if let Some(info) = shell.get("assetInformation").and_then(Json::as_object) {
        if let Some(kind) = json_string(info.get("assetKind")) {
            slots.push(("asset-kind".to_string(), inline::quote_sel_string(&kind)));
        }
        if let Some(global) = json_string(info.get("globalAssetId")) {
            slots.push((
                "global-asset-id".to_string(),
                inline::quote_sel_string(&global),
            ));
        }
        if let Some(asset_type) = info.get("assetType") {
            if let Some(text) = value_text_json(asset_type) {
                slots.push(("asset-type".to_string(), inline::quote_sel_string(&text)));
            } else {
                slots.push((
                    "asset-type".to_string(),
                    inline::quote_sel_string(&asset_type.to_string()),
                ));
            }
        }
        for (key, value) in info {
            if !matches!(key.as_str(), "assetKind" | "globalAssetId" | "assetType") {
                slots.push((
                    format!("asset-{}", field_slot(key)),
                    inline::quote_sel_string(&value.to_string()),
                ));
            }
        }
    }
    if let Some(category) = json_string(shell.get("category")) {
        slots.push(("category".to_string(), inline::quote_sel_string(&category)));
    }
    if let Some(semantic_id) = shell.get("semanticId") {
        slots.push((
            "semantic-id".to_string(),
            inline::quote_sel_string(&semantic_id.to_string()),
        ));
    }
    let mut blocks = Vec::new();
    if let Some(references) = shell.get("submodels").and_then(Json::as_array) {
        for reference in references {
            let value = reference
                .get("keys")
                .and_then(Json::as_array)
                .and_then(|keys| keys.first())
                .and_then(|key| key.get("value"))
                .and_then(Json::as_str)
                .unwrap_or("")
                .to_string();
            blocks.push(Block::Typed {
                type_value: "aas.submodel-reference".to_string(),
                id: None,
                title: Some(text_title(&value)),
                slots: vec![("value".to_string(), inline::quote_sel_string(&value))],
                blocks: Vec::new(),
            });
        }
    }
    import_administration(shell, &mut slots, losses, &format!("aas.shells[{_index}]"));
    preserve_extras(
        shell,
        &[
            "modelType",
            "id",
            "idShort",
            "assetInformation",
            "category",
            "semanticId",
            "submodels",
            "description",
            "displayName",
            "administration",
        ],
        &mut slots,
    );
    for (field, slot) in [
        ("description", "description"),
        ("displayName", "display-name"),
    ] {
        if let Some(values) = shell.get(field) {
            append_lang_string_blocks(values, slot, None, &mut blocks);
        }
    }
    let _ = losses;
    Block::Typed {
        type_value: "aas.asset-administration-shell".to_string(),
        id: None,
        title: Some(text_title(&id_short)),
        slots,
        blocks,
    }
}

fn import_submodel(submodel: &Map<String, Json>, index: usize, losses: &mut Vec<Loss>) -> Block {
    let id_short = json_string(submodel.get("idShort")).unwrap_or_else(|| "Submodel".to_string());
    let mut slots = Vec::new();
    if let Some(id) = json_string(submodel.get("id")) {
        slots.push(("aas-id".to_string(), inline::quote_sel_string(&id)));
    }
    if let Some(id_short) = json_string(submodel.get("idShort")) {
        slots.push(("id-short".to_string(), inline::quote_sel_string(&id_short)));
    }
    for (field, slot) in [("kind", "kind"), ("category", "category")] {
        if let Some(value) = json_string(submodel.get(field)) {
            slots.push((slot.to_string(), inline::quote_sel_string(&value)));
        }
    }
    if let Some(semantic_id) = submodel.get("semanticId") {
        slots.push((
            "semantic-id".to_string(),
            inline::quote_sel_string(&semantic_id.to_string()),
        ));
    }
    let mut blocks = Vec::new();
    if let Some(elements) = submodel.get("submodelElements").and_then(Json::as_array) {
        for (element_index, element) in elements.iter().enumerate() {
            let Some(element) = element.as_object() else {
                losses.push(Loss {
                    path: format!("aas.submodels[{index}].submodelElements[{element_index}]"),
                    reason: "the submodel element is not a JSON object; it is skipped".to_string(),
                });
                continue;
            };
            blocks.push(import_submodel_element(
                element,
                &format!("aas.submodels[{index}].submodelElements[{element_index}]"),
                losses,
            ));
        }
    }
    import_administration(
        submodel,
        &mut slots,
        losses,
        &format!("aas.submodels[{index}]"),
    );
    preserve_extras(
        submodel,
        &[
            "modelType",
            "id",
            "idShort",
            "kind",
            "category",
            "semanticId",
            "submodelElements",
            "description",
            "displayName",
            "administration",
        ],
        &mut slots,
    );
    for (field, slot) in [
        ("description", "description"),
        ("displayName", "display-name"),
    ] {
        if let Some(values) = submodel.get(field) {
            append_lang_string_blocks(values, slot, None, &mut blocks);
        }
    }
    Block::Typed {
        type_value: "aas.submodel".to_string(),
        id: None,
        title: Some(text_title(&id_short)),
        slots,
        blocks,
    }
}

fn append_lang_string_blocks(
    value: &Json,
    field: &str,
    element_slot: Option<&str>,
    blocks: &mut Vec<Block>,
) {
    if let Some(array) = value.as_array() {
        for item in array {
            if let Some(language) = json_string(item.get("language")) {
                let text = json_string(item.get("text")).unwrap_or_default();
                let mut slots = vec![
                    ("field".to_string(), inline::quote_sel_string(field)),
                    ("language".to_string(), inline::quote_sel_string(&language)),
                ];
                if let Some(element_slot) = element_slot {
                    slots.push((
                        "element".to_string(),
                        inline::quote_sel_string(element_slot),
                    ));
                }
                blocks.push(Block::Typed {
                    type_value: "aas.lang-string".to_string(),
                    id: None,
                    title: Some(text_title(&text)),
                    slots,
                    blocks: Vec::new(),
                });
            }
        }
    }
}

fn element_type_value(model_type: &str) -> String {
    match model_type {
        "Property" => "aas.property".to_string(),
        "MultiLanguageProperty" => "aas.multi-language-property".to_string(),
        "SubmodelElementCollection" => "aas.submodel-element-collection".to_string(),
        "SubmodelElementList" => "aas.submodel-element-list".to_string(),
        "Range" => "aas.range".to_string(),
        "ReferenceElement" => "aas.reference-element".to_string(),
        "File" => "aas.file".to_string(),
        "Blob" => "aas.blob".to_string(),
        "Operation" => "aas.operation".to_string(),
        "Entity" => "aas.entity".to_string(),
        "RelationshipElement" => "aas.relationship-element".to_string(),
        "AnnotatedRelationshipElement" => "aas.annotated-relationship-element".to_string(),
        "BasicEventElement" => "aas.basic-event-element".to_string(),
        "Capability" => "aas.capability".to_string(),
        other => {
            if other.is_empty() {
                "aas.submodel-element".to_string()
            } else {
                format!("aas.{}", field_slot(other))
            }
        }
    }
}

fn model_type_for_slot(type_value: &str) -> &'static str {
    match type_value {
        "aas.property" => "Property",
        "aas.multi-language-property" => "MultiLanguageProperty",
        "aas.submodel-element-collection" => "SubmodelElementCollection",
        "aas.submodel-element-list" => "SubmodelElementList",
        "aas.range" => "Range",
        "aas.reference-element" => "ReferenceElement",
        "aas.file" => "File",
        "aas.blob" => "Blob",
        "aas.operation" => "Operation",
        "aas.entity" => "Entity",
        "aas.relationship-element" => "RelationshipElement",
        "aas.annotated-relationship-element" => "AnnotatedRelationshipElement",
        "aas.basic-event-element" => "BasicEventElement",
        "aas.capability" => "Capability",
        _ => "SubmodelElement",
    }
}

fn import_submodel_element(
    element: &Map<String, Json>,
    path: &str,
    losses: &mut Vec<Loss>,
) -> Block {
    let model_type =
        json_string(element.get("modelType")).unwrap_or_else(|| "SubmodelElement".to_string());
    let type_value = element_type_value(&model_type);
    let id_short = json_string(element.get("idShort"));
    let mut slots = Vec::new();
    if let Some(id_short) = &id_short {
        slots.push(("id-short".to_string(), inline::quote_sel_string(id_short)));
    }
    if let Some(category) = json_string(element.get("category")) {
        slots.push(("category".to_string(), inline::quote_sel_string(&category)));
    }
    if let Some(semantic_id) = element.get("semanticId") {
        slots.push((
            "semantic-id".to_string(),
            inline::quote_sel_string(&semantic_id.to_string()),
        ));
    }
    if let Some(value_type) = json_string(element.get("valueType")) {
        slots.push((
            "value-type".to_string(),
            inline::quote_sel_string(&value_type),
        ));
    }
    if let Some(value) = element.get("value") {
        match model_type.as_str() {
            "Property" => {
                if let Some(text) = value_text_json(value) {
                    slots.push(("value".to_string(), inline::quote_sel_string(&text)));
                } else {
                    losses.push(Loss {
                        path: path.to_string(),
                        reason: format!(
                            "the Property value `{}` is not a scalar; it is preserved opaquely",
                            value
                        ),
                    });
                    slots.push((
                        "extra-value".to_string(),
                        inline::quote_sel_string(&value.to_string()),
                    ));
                }
            }
            "File" | "Blob" => {
                if let Some(text) = json_string(Some(value)) {
                    slots.push(("value".to_string(), inline::quote_sel_string(&text)));
                }
            }
            "ReferenceElement" => {
                slots.push((
                    "value".to_string(),
                    inline::quote_sel_string(&value.to_string()),
                ));
            }
            _ => {}
        }
    }
    if model_type == "Range" {
        if let Some(min) = element.get("min").and_then(value_text_json) {
            slots.push(("min".to_string(), inline::quote_sel_string(&min)));
        }
        if let Some(max) = element.get("max").and_then(value_text_json) {
            slots.push(("max".to_string(), inline::quote_sel_string(&max)));
        }
    }
    if let Some(content_type) = json_string(element.get("contentType")) {
        slots.push((
            "content-type".to_string(),
            inline::quote_sel_string(&content_type),
        ));
    }
    for (field, slot) in [
        ("entityType", "entity-type"),
        ("globalAssetId", "global-asset-id"),
        ("observed", "observed"),
        ("direction", "direction"),
        ("state", "state"),
        ("orderRelevant", "order-relevant"),
        ("typeValueListElement", "type-value-list-element"),
        ("valueTypeListElement", "value-type-list-element"),
    ] {
        if let Some(value) = element.get(field) {
            if let Some(text) = value_text_json(value) {
                slots.push((slot.to_string(), inline::quote_sel_string(&text)));
            }
        }
    }
    if let Some(list_element) = element.get("semanticIdListElement") {
        slots.push((
            "semantic-id-list-element".to_string(),
            inline::quote_sel_string(&list_element.to_string()),
        ));
    }
    if let Some(first) = element.get("first") {
        slots.push((
            "first".to_string(),
            inline::quote_sel_string(&first.to_string()),
        ));
    }
    if let Some(second) = element.get("second") {
        slots.push((
            "second".to_string(),
            inline::quote_sel_string(&second.to_string()),
        ));
    }
    let mut blocks = Vec::new();
    import_qualifiers(element, &mut blocks, path, losses);
    if let Some(values) = element.get("value").and_then(Json::as_array) {
        match model_type.as_str() {
            "MultiLanguageProperty" => {
                append_lang_string_blocks(&Json::Array(values.clone()), "value", None, &mut blocks);
            }
            "SubmodelElementCollection" | "SubmodelElementList" => {
                for (index, child) in values.iter().enumerate() {
                    if let Some(child) = child.as_object() {
                        blocks.push(import_submodel_element(
                            child,
                            &format!("{path}.value[{index}]"),
                            losses,
                        ));
                    }
                }
            }
            _ => {}
        }
    }
    for (field, slot) in [
        ("statements", "statements"),
        ("annotations", "annotations"),
        ("inputVariables", "input-variables"),
        ("outputVariables", "output-variables"),
        ("inoutputVariables", "inoutput-variables"),
    ] {
        if let Some(values) = element.get(field) {
            let items: Vec<Block> = match values.as_array() {
                Some(array) => array
                    .iter()
                    .filter_map(|item| item.as_object())
                    .map(|child| {
                        let value = child
                            .get("value")
                            .and_then(Json::as_object)
                            .unwrap_or(child);
                        import_submodel_element(value, path, losses)
                    })
                    .collect(),
                None => Vec::new(),
            };
            if items.is_empty() {
                slots.push((
                    format!("extra-{}", field_slot(field)),
                    inline::quote_sel_string(&values.to_string()),
                ));
            } else {
                blocks.extend(items);
            }
            let _ = slot;
        }
    }
    for (field, slot) in [
        ("description", "description"),
        ("displayName", "display-name"),
    ] {
        if let Some(values) = element.get(field) {
            append_lang_string_blocks(values, slot, None, &mut blocks);
        }
    }
    preserve_extras(
        element,
        &[
            "modelType",
            "idShort",
            "category",
            "semanticId",
            "valueType",
            "value",
            "min",
            "max",
            "contentType",
            "entityType",
            "globalAssetId",
            "observed",
            "direction",
            "state",
            "orderRelevant",
            "typeValueListElement",
            "valueTypeListElement",
            "semanticIdListElement",
            "qualifiers",
            "first",
            "second",
            "statements",
            "annotations",
            "inputVariables",
            "outputVariables",
            "inoutputVariables",
            "description",
            "displayName",
        ],
        &mut slots,
    );
    Block::Typed {
        type_value,
        id: None,
        title: id_short.map(|name| text_title(&name)),
        slots,
        blocks,
    }
}

fn value_text_json(value: &Json) -> Option<String> {
    match value {
        Json::String(text) => Some(text.clone()),
        Json::Number(number) => Some(number.to_string()),
        Json::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

fn import_concept_description(
    concept: &Map<String, Json>,
    _index: usize,
    losses: &mut Vec<Loss>,
) -> Block {
    let id_short =
        json_string(concept.get("idShort")).unwrap_or_else(|| "ConceptDescription".to_string());
    let mut slots = Vec::new();
    if let Some(id) = json_string(concept.get("id")) {
        slots.push(("aas-id".to_string(), inline::quote_sel_string(&id)));
    }
    if let Some(id_short) = json_string(concept.get("idShort")) {
        slots.push(("id-short".to_string(), inline::quote_sel_string(&id_short)));
    }
    if let Some(case_of) = concept.get("isCaseOf") {
        slots.push((
            "is-case-of".to_string(),
            inline::quote_sel_string(&case_of.to_string()),
        ));
    }
    let mut blocks = Vec::new();
    if let Some(specifications) = concept
        .get("embeddedDataSpecifications")
        .and_then(Json::as_array)
    {
        for specification in specifications {
            if let Some(content) = specification
                .get("dataSpecificationContent")
                .and_then(Json::as_object)
            {
                let mut spec_slots = Vec::new();
                if let Some(data_specification) = specification.get("dataSpecification") {
                    spec_slots.push((
                        "data-specification".to_string(),
                        inline::quote_sel_string(&data_specification.to_string()),
                    ));
                }
                for (field, slot) in [
                    ("dataType", "data-type"),
                    ("unit", "unit"),
                    ("valueFormat", "value-format"),
                ] {
                    if let Some(text) = content.get(field).and_then(value_text_json) {
                        spec_slots.push((slot.to_string(), inline::quote_sel_string(&text)));
                    }
                }
                let mut spec_blocks = Vec::new();
                for (field, slot) in [
                    ("preferredName", "preferred-name"),
                    ("shortName", "short-name"),
                    ("definition", "definition"),
                ] {
                    if let Some(values) = content.get(field) {
                        append_lang_string_blocks(values, slot, None, &mut spec_blocks);
                    }
                }
                if let Some(list) = content.get("valueList") {
                    spec_slots.push((
                        "value-list".to_string(),
                        inline::quote_sel_string(&list.to_string()),
                    ));
                }
                if let Some(value_id) = content.get("valueId") {
                    spec_slots.push((
                        "value-id".to_string(),
                        inline::quote_sel_string(&value_id.to_string()),
                    ));
                }
                preserve_extras(
                    content,
                    &[
                        "modelType",
                        "preferredName",
                        "shortName",
                        "definition",
                        "dataType",
                        "unit",
                        "valueFormat",
                        "valueList",
                        "valueId",
                    ],
                    &mut spec_slots,
                );
                blocks.push(Block::Typed {
                    type_value: "aas.data-specification-iec61360".to_string(),
                    id: None,
                    title: Some(text_title("DataSpecificationIec61360")),
                    slots: spec_slots,
                    blocks: spec_blocks,
                });
            } else {
                losses.push(Loss {
                    path: "aas.conceptDescription.embeddedDataSpecifications".to_string(),
                    reason:
                        "the embedded data specification has no content; it is preserved opaquely"
                            .to_string(),
                });
            }
        }
    }
    import_administration(concept, &mut slots, losses, "aas.conceptDescriptions");
    preserve_extras(
        concept,
        &[
            "modelType",
            "id",
            "idShort",
            "isCaseOf",
            "embeddedDataSpecifications",
            "administration",
        ],
        &mut slots,
    );
    Block::Typed {
        type_value: "aas.concept-description".to_string(),
        id: None,
        title: Some(text_title(&id_short)),
        slots,
        blocks,
    }
}

// --- export -----------------------------------------------------------------

/// Project a model graph to an IDTA 02099-1 AAS environment JSON with its
/// loss report.
pub fn write(document: &Document) -> (String, Vec<Loss>) {
    if document.root.type_value == "aas.environment" {
        write_environment_document(document)
    } else {
        write_generated_environment(document)
    }
}

fn write_environment_document(document: &Document) -> (String, Vec<Loss>) {
    let mut shells = Vec::new();
    let mut submodels = Vec::new();
    let mut concepts = Vec::new();
    let mut losses = Vec::new();
    for value in &document.root.content {
        let Value::Node(node) = value else {
            continue;
        };
        let path = child_path("document", node);
        match node.type_value.as_str() {
            "aas.asset-administration-shell" => {
                shells.push(export_shell(node, &path, &mut losses));
            }
            "aas.submodel" => {
                submodels.push(export_submodel(node, &path, &mut losses));
            }
            "aas.concept-description" => {
                concepts.push(export_concept_description(node, &path, &mut losses));
            }
            other => losses.push(Loss {
                path,
                reason: format!(
                    "an aas.environment carries shell, submodel and concept-description nodes; `{other}` is not carried"
                ),
            }),
        }
    }
    let mut environment = Map::new();
    environment.insert("assetAdministrationShells".to_string(), Json::Array(shells));
    environment.insert("submodels".to_string(), Json::Array(submodels));
    environment.insert("conceptDescriptions".to_string(), Json::Array(concepts));
    for slot in document.root.slots.keys() {
        if slot != "meta" && slot != "title" && slot != "prefixes" {
            losses.push(Loss {
                path: format!("document.{slot}"),
                reason: format!("the aas.environment slot `{slot}` is not carried"),
            });
        }
    }
    let text = serde_json::to_string_pretty(&Json::Object(environment))
        .unwrap_or_else(|_| "{}".to_string());
    (text, losses)
}

fn base_element(
    node: &Node,
    model_type: &str,
    path: &str,
    losses: &mut Vec<Loss>,
) -> Map<String, Json> {
    let mut object = Map::new();
    object.insert(
        "modelType".to_string(),
        Json::String(model_type.to_string()),
    );
    if let Some(title) = slot_text(node, "title").or_else(|| slot_short(node)) {
        object.insert("idShort".to_string(), Json::String(title));
    }
    for (slot, key) in [
        ("category", "category"),
        ("value-type", "valueType"),
        ("content-type", "contentType"),
    ] {
        if let Some(value) = slot_text(node, slot) {
            object.insert(key.to_string(), Json::String(value));
        }
    }
    if let Some(value) = slot_text(node, "semantic-id") {
        match serde_json::from_str::<Json>(&value) {
            Ok(json) => {
                object.insert("semanticId".to_string(), json);
            }
            Err(_) => {
                object.insert("semanticId".to_string(), Json::String(value));
            }
        }
    }
    for (slot, key) in [
        ("entity-type", "entityType"),
        ("global-asset-id", "globalAssetId"),
        ("observed", "observed"),
        ("direction", "direction"),
        ("state", "state"),
        ("order-relevant", "orderRelevant"),
    ] {
        if let Some(value) = node.slots.get(slot) {
            if let Some(text) = value_text(value) {
                let json = match text.as_str() {
                    "true" => Json::Bool(true),
                    "false" => Json::Bool(false),
                    _ => Json::String(text),
                };
                object.insert(key.to_string(), json);
            }
        }
    }
    for (slot, key) in [("first", "first"), ("second", "second")] {
        if let Some(value) = slot_text(node, slot) {
            match serde_json::from_str::<Json>(&value) {
                Ok(json) => {
                    object.insert(key.to_string(), json);
                }
                Err(_) => losses.push(Loss {
                    path: format!("{path}.{slot}"),
                    reason: format!("the slot `{slot}` is not valid JSON; it is not carried"),
                }),
            }
        }
    }
    let _ = losses;
    object
}

fn slot_short(node: &Node) -> Option<String> {
    slot_text(node, "id-short")
}

fn export_shell(node: &Node, path: &str, losses: &mut Vec<Loss>) -> Json {
    let mut object = base_element(node, "AssetAdministrationShell", path, losses);
    if let Some(id) = slot_text(node, "aas-id").or_else(|| node.id.clone()) {
        object.insert("id".to_string(), Json::String(id));
    }
    let mut information = Map::new();
    if let Some(kind) = slot_text(node, "asset-kind") {
        information.insert("assetKind".to_string(), Json::String(kind));
    }
    if let Some(global) = slot_text(node, "global-asset-id") {
        information.insert("globalAssetId".to_string(), Json::String(global));
    }
    if let Some(asset_type) = node.slots.get("asset-type") {
        if let Some(text) = value_text(asset_type) {
            let json = serde_json::from_str::<Json>(&text).unwrap_or(Json::String(text));
            information.insert("assetType".to_string(), json);
        }
    }
    for (slot, value) in &node.slots {
        if matches!(
            slot.as_str(),
            "asset-kind" | "global-asset-id" | "asset-type"
        ) {
            continue;
        }
        if let Some(key) = slot.strip_prefix("asset-") {
            if let Some(text) = value_text(value) {
                match serde_json::from_str::<Json>(&text) {
                    Ok(json) => {
                        information.insert(json_key(key), json);
                    }
                    Err(_) => {
                        information.insert(json_key(key), Json::String(text));
                    }
                }
            }
        }
    }
    if !information.is_empty() {
        object.insert("assetInformation".to_string(), Json::Object(information));
    }
    let mut references = Vec::new();
    for value in &node.content {
        let Value::Node(child) = value else {
            continue;
        };
        if child.type_value == "aas.submodel-reference" {
            if let Some(value) = slot_text(child, "value") {
                references.push(json!({
                    "type": "ModelReference",
                    "keys": [{"type": "Submodel", "value": value}]
                }));
            }
        } else if child.type_value == "aas.lang-string" {
            // handled below
        } else {
            losses.push(Loss {
                path: child_path(path, child),
                reason: format!(
                    "an AAS shell carries submodel references and language strings; `{}` is not carried",
                    child.type_value
                ),
            });
        }
    }
    if !references.is_empty() {
        object.insert("submodels".to_string(), Json::Array(references));
    }
    write_administration(node, &mut object, path, losses);
    apply_lang_strings(node, &mut object, path, losses);
    apply_extras(node, &mut object, path, losses);
    Json::Object(object)
}

fn export_submodel(node: &Node, path: &str, losses: &mut Vec<Loss>) -> Json {
    let mut object = base_element(node, "Submodel", path, losses);
    if let Some(id) = slot_text(node, "aas-id").or_else(|| node.id.clone()) {
        object.insert("id".to_string(), Json::String(id));
    }
    if let Some(kind) = slot_text(node, "kind") {
        object.insert("kind".to_string(), Json::String(kind));
    }
    let mut elements = Vec::new();
    for value in &node.content {
        let Value::Node(child) = value else {
            continue;
        };
        if child.type_value == "aas.lang-string" {
            continue;
        }
        elements.push(export_submodel_element(
            child,
            &child_path(path, child),
            losses,
        ));
    }
    if !elements.is_empty() {
        object.insert("submodelElements".to_string(), Json::Array(elements));
    }
    write_administration(node, &mut object, path, losses);
    apply_lang_strings(node, &mut object, path, losses);
    apply_extras(node, &mut object, path, losses);
    Json::Object(object)
}

fn export_submodel_element(node: &Node, path: &str, losses: &mut Vec<Loss>) -> Json {
    let type_value = node.type_value.as_str();
    let model_type = model_type_for_slot(type_value);
    if model_type == "SubmodelElement" {
        losses.push(Loss {
            path: path.to_string(),
            reason: format!(
                "the node type `{type_value}` has no AAS modelType; SubmodelElement is written"
            ),
        });
    }
    let mut object = base_element(node, model_type, path, losses);
    for (slot, key) in [
        ("type-value-list-element", "typeValueListElement"),
        ("value-type-list-element", "valueTypeListElement"),
    ] {
        if let Some(value) = slot_text(node, slot) {
            object.insert(key.to_string(), Json::String(value));
        }
    }
    if let Some(value) = slot_text(node, "semantic-id-list-element") {
        let json = serde_json::from_str::<Json>(&value).unwrap_or(Json::String(value));
        object.insert("semanticIdListElement".to_string(), json);
    }
    for (slot, key) in [("min", "min"), ("max", "max"), ("value", "value")] {
        if let Some(value) = node.slots.get(slot) {
            let json = match value {
                Value::Text(text) => {
                    if slot == "value" && model_type == "ReferenceElement" {
                        serde_json::from_str::<Json>(text)
                            .unwrap_or_else(|_| Json::String(text.clone()))
                    } else {
                        Json::String(text.clone())
                    }
                }
                Value::Number(number) => Json::String(number.to_string()),
                Value::Boolean(flag) => Json::String(flag.to_string()),
                other => match value_text(other) {
                    Some(text) => Json::String(text),
                    None => continue,
                },
            };
            object.insert(key.to_string(), json);
        }
    }
    let mut children = Vec::new();
    let mut lang_strings = Vec::new();
    for value in &node.content {
        let Value::Node(child) = value else {
            continue;
        };
        if child.type_value == "aas.lang-string" {
            lang_strings.push(child.as_ref());
        } else if child.type_value == "aas.qualifier" {
            // Qualifiers are exported as the element's `qualifiers` array.
        } else {
            children.push(export_submodel_element(
                child,
                &child_path(path, child),
                losses,
            ));
        }
    }
    match model_type {
        "MultiLanguageProperty" => {
            let mut values = Vec::new();
            for child in &lang_strings {
                if slot_text(child, "field").as_deref() == Some("value") {
                    values.push(lang_string_value(child));
                }
            }
            if !values.is_empty() {
                object.insert("value".to_string(), Json::Array(values));
            }
        }
        "SubmodelElementCollection" | "SubmodelElementList" => {
            if !children.is_empty() {
                object.insert("value".to_string(), Json::Array(children));
            }
        }
        _ => {
            if !children.is_empty() {
                losses.push(Loss {
                    path: path.to_string(),
                    reason: format!(
                        "the nested elements of `{model_type}` have no AAS value field here; they are not carried"
                    ),
                });
            }
        }
    }
    export_qualifiers(node, &mut object, path, losses);
    apply_lang_strings_with(node, &mut object, &lang_strings, path, losses);
    apply_extras(node, &mut object, path, losses);
    Json::Object(object)
}

fn lang_string_value(node: &Node) -> Json {
    json!({
        "language": slot_text(node, "language").unwrap_or_else(|| "en".to_string()),
        "text": node.slots.get("title").and_then(value_text).unwrap_or_default(),
    })
}

fn apply_lang_strings(
    node: &Node,
    object: &mut Map<String, Json>,
    path: &str,
    losses: &mut Vec<Loss>,
) {
    let children: Vec<&Node> = node
        .content
        .iter()
        .filter_map(|value| match value {
            Value::Node(child) if child.type_value == "aas.lang-string" => Some(child.as_ref()),
            _ => None,
        })
        .collect();
    apply_lang_strings_with(node, object, &children, path, losses);
}

fn apply_lang_strings_with(
    _node: &Node,
    object: &mut Map<String, Json>,
    children: &[&Node],
    _path: &str,
    _losses: &mut Vec<Loss>,
) {
    let mut description = Vec::new();
    let mut display_name = Vec::new();
    let mut preferred_name = Vec::new();
    let mut short_name = Vec::new();
    let mut definition = Vec::new();
    for child in children {
        let field = slot_text(child, "field").unwrap_or_default();
        let value = lang_string_value(child);
        match field.as_str() {
            "description" => description.push(value),
            "display-name" => display_name.push(value),
            "preferred-name" => preferred_name.push(value),
            "short-name" => short_name.push(value),
            "definition" => definition.push(value),
            _ => {}
        }
    }
    if !description.is_empty() {
        object.insert("description".to_string(), Json::Array(description.clone()));
    }
    if !display_name.is_empty() {
        object.insert("displayName".to_string(), Json::Array(display_name.clone()));
    }
    if !preferred_name.is_empty() {
        let specs = object
            .entry("embeddedDataSpecifications".to_string())
            .or_insert_with(|| Json::Array(vec![Json::Object(Map::new())]));
        if let Json::Array(items) = specs {
            if let Some(first) = items.first_mut() {
                if let Some(entry) = first.as_object_mut() {
                    let content = entry
                        .entry("dataSpecificationContent".to_string())
                        .or_insert_with(|| Json::Object(Map::new()));
                    if let Json::Object(content) = content {
                        content.insert(
                            "preferredName".to_string(),
                            Json::Array(preferred_name.clone()),
                        );
                        if !definition.is_empty() {
                            content
                                .insert("definition".to_string(), Json::Array(definition.clone()));
                        }
                        if !short_name.is_empty() {
                            content
                                .insert("shortName".to_string(), Json::Array(short_name.clone()));
                        }
                    }
                }
            }
        }
    }
}

fn apply_extras(node: &Node, object: &mut Map<String, Json>, path: &str, losses: &mut Vec<Loss>) {
    for (slot, value) in &node.slots {
        if let Some(key) = slot.strip_prefix("extra-") {
            if let Some(text) = value_text(value) {
                match serde_json::from_str::<Json>(&text) {
                    Ok(json) => {
                        object.insert(json_key(key), json);
                    }
                    Err(_) => losses.push(Loss {
                        path: format!("{path}.{slot}"),
                        reason: format!(
                            "the opaque JSON slot `{slot}` does not parse; it is not carried"
                        ),
                    }),
                }
            }
        } else if !matches!(
            slot.as_str(),
            "title"
                | "aas-id"
                | "id-short"
                | "category"
                | "semantic-id"
                | "value-type"
                | "content-type"
                | "value"
                | "min"
                | "max"
                | "asset-kind"
                | "global-asset-id"
                | "kind"
                | "is-case-of"
                | "entity-type"
                | "observed"
                | "direction"
                | "state"
                | "order-relevant"
                | "first"
                | "second"
                | "data-specification"
                | "data-type"
                | "unit"
                | "value-format"
                | "value-list"
                | "value-id"
                | "element"
                | "field"
                | "language"
                | "version"
                | "revision"
                | "creator"
                | "template-id"
                | "asset-type"
                | "type-value-list-element"
                | "value-type-list-element"
                | "semantic-id-list-element"
        ) && !slot.starts_with("asset-")
        {
            losses.push(Loss {
                path: format!("{path}.{slot}"),
                reason: format!("the AAS slot `{slot}` is not carried"),
            });
        }
    }
}

fn json_key(kebab: &str) -> String {
    let mut out = String::new();
    let mut uppercase = false;
    for character in kebab.chars() {
        if character == '-' {
            uppercase = true;
        } else if uppercase {
            out.extend(character.to_uppercase());
            uppercase = false;
        } else {
            out.push(character);
        }
    }
    out
}

fn export_concept_description(node: &Node, path: &str, losses: &mut Vec<Loss>) -> Json {
    let mut object = Map::new();
    object.insert(
        "modelType".to_string(),
        Json::String("ConceptDescription".to_string()),
    );
    if let Some(id) = slot_text(node, "aas-id").or_else(|| node.id.clone()) {
        object.insert("id".to_string(), Json::String(id));
    }
    if let Some(id_short) = slot_text(node, "title").or_else(|| slot_short(node)) {
        object.insert("idShort".to_string(), Json::String(id_short));
    }
    if let Some(case_of) = slot_text(node, "is-case-of") {
        match serde_json::from_str::<Json>(&case_of) {
            Ok(json) => {
                object.insert("isCaseOf".to_string(), json);
            }
            Err(_) => losses.push(Loss {
                path: format!("{path}.is-case-of"),
                reason: "isCaseOf is not valid JSON; it is not carried".to_string(),
            }),
        }
    }
    let mut specifications = Vec::new();
    let mut lang_children: Vec<&Node> = Vec::new();
    for value in &node.content {
        let Value::Node(child) = value else {
            continue;
        };
        if child.type_value == "aas.lang-string" {
            lang_children.push(child.as_ref());
            continue;
        }
        if child.type_value == "aas.data-specification-iec61360" {
            let mut content = Map::new();
            content.insert(
                "modelType".to_string(),
                Json::String("DataSpecificationIec61360".to_string()),
            );
            for (slot, key) in [
                ("data-type", "dataType"),
                ("unit", "unit"),
                ("value-format", "valueFormat"),
            ] {
                if let Some(value) = slot_text(child, slot) {
                    content.insert(key.to_string(), Json::String(value));
                }
            }
            for (slot, key) in [("value-list", "valueList"), ("value-id", "valueId")] {
                if let Some(value) = slot_text(child, slot) {
                    if let Ok(json) = serde_json::from_str::<Json>(&value) {
                        content.insert(key.to_string(), json);
                    }
                }
            }
            let mut lang_groups: Vec<&Node> = Vec::new();
            for value in &child.content {
                if let Value::Node(grand) = value {
                    if grand.type_value == "aas.lang-string" {
                        lang_groups.push(grand);
                    }
                }
            }
            populate_lang_groups(&lang_groups, &mut content);
            for (slot, value) in &child.slots {
                if let Some(key) = slot.strip_prefix("extra-") {
                    if let Some(text) = value_text(value) {
                        if let Ok(json) = serde_json::from_str::<Json>(&text) {
                            content.insert(json_key(key), json);
                        }
                    }
                } else if !matches!(
                    slot.as_str(),
                    "title"
                        | "data-specification"
                        | "data-type"
                        | "unit"
                        | "value-format"
                        | "value-list"
                        | "value-id"
                ) {
                    losses.push(Loss {
                        path: format!("{path}.{slot}"),
                        reason: format!("the data-specification slot `{slot}` is not carried"),
                    });
                }
            }
            let mut specification = Map::new();
            if let Some(data_specification) = slot_text(child, "data-specification") {
                if let Ok(json) = serde_json::from_str::<Json>(&data_specification) {
                    specification.insert("dataSpecification".to_string(), json);
                }
            }
            specification.insert(
                "dataSpecificationContent".to_string(),
                Json::Object(content),
            );
            specifications.push(Json::Object(specification));
        } else {
            losses.push(Loss {
                path: child_path(path, child),
                reason: format!(
                    "a concept description carries data-specification and language-string children; `{}` is not carried",
                    child.type_value
                ),
            });
        }
    }
    if !specifications.is_empty() {
        object.insert(
            "embeddedDataSpecifications".to_string(),
            Json::Array(specifications),
        );
    }
    populate_lang_groups(&lang_children, &mut object);
    write_administration(node, &mut object, path, losses);
    apply_extras(node, &mut object, path, losses);
    Json::Object(object)
}

fn populate_lang_groups(children: &[&Node], target: &mut Map<String, Json>) {
    let mut fields: std::collections::BTreeMap<String, Vec<Json>> =
        std::collections::BTreeMap::new();
    for child in children {
        let field = slot_text(child, "field").unwrap_or_default();
        fields
            .entry(field)
            .or_default()
            .push(lang_string_value(child));
    }
    for (field, values) in fields {
        let key = match field.as_str() {
            "description" => "description",
            "display-name" => "displayName",
            "preferred-name" => "preferredName",
            "short-name" => "shortName",
            "definition" => "definition",
            _ => continue,
        };
        target.insert(key.to_string(), Json::Array(values));
    }
}

// --- generic document -------------------------------------------------------

fn sanitize_id_short(text: &str, fallback: &str) -> String {
    let mut out = String::new();
    for character in text.chars() {
        if character.is_ascii_alphanumeric() || character == '_' {
            out.push(character);
        } else if character.is_ascii_whitespace() || character == '-' {
            out.push('_');
        }
    }
    if out.is_empty() {
        fallback.to_string()
    } else if out.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        format!("_{out}")
    } else {
        out
    }
}

fn write_generated_environment(document: &Document) -> (String, Vec<Loss>) {
    let mut losses = Vec::new();
    let title = slot_text(&document.root, "title").unwrap_or_default();
    let slug_base = document
        .root
        .id
        .clone()
        .filter(|id| !id.trim().is_empty())
        .unwrap_or_else(|| "document".to_string());
    let slug = sanitize_id_short(&slug_base, "document").to_ascii_lowercase();
    let shell_id = format!("urn:selagraph:aas:shell:{slug}");
    let submodel_id = format!("urn:selagraph:aas:submodel:{slug}");
    let id_short = sanitize_id_short(
        if title.trim().is_empty() {
            &slug
        } else {
            &title
        },
        "SelagraphDocument",
    );
    if let Some(root_id) = &document.root.id {
        if sanitize_id_short(root_id, "document") != *root_id {
            losses.push(Loss {
                path: "document.id".to_string(),
                reason: format!(
                    "the Selagraph identifier `{root_id}` is sanitized to the AAS idShort `{}`",
                    sanitize_id_short(root_id, "document")
                ),
            });
        }
    }
    for slot in document.root.slots.keys() {
        if !matches!(slot.as_str(), "title" | "meta") {
            losses.push(Loss {
                path: format!("document.{slot}"),
                reason: format!("the document slot `{slot}` has no AAS mapping; it is not carried"),
            });
        }
    }
    let mut elements = Vec::new();
    let mut element_index = 0usize;
    for value in &document.root.content {
        match value {
            Value::Text(text) => {
                if text.trim().is_empty() {
                    continue;
                }
                element_index += 1;
                let converted =
                    sel_inline_to_plain(text.trim(), "AAS JSON", "document", &mut losses);
                elements.push(property_element(
                    &format!("text_{element_index}"),
                    &converted,
                ));
            }
            Value::Node(node) => {
                if node.type_value == "use" {
                    continue;
                }
                let path = child_path("document", node);
                if node.slots.contains_key("depth") {
                    elements.push(section_element(node, &path, &mut losses));
                } else {
                    elements.push(block_element(node, &path, &mut losses, &mut element_index));
                }
            }
            _ => {}
        }
    }
    let shell = json!({
        "modelType": "AssetAdministrationShell",
        "id": shell_id,
        "idShort": id_short,
        "assetInformation": {
            "assetKind": "Instance",
            "globalAssetId": format!("urn:selagraph:aas:asset:{slug}")
        },
        "submodels": [{
            "type": "ModelReference",
            "keys": [{"type": "Submodel", "value": submodel_id}]
        }]
    });
    let submodel = json!({
        "modelType": "Submodel",
        "id": submodel_id,
        "idShort": id_short,
        "kind": "Instance",
        "submodelElements": elements
    });
    let environment = json!({
        "assetAdministrationShells": [shell],
        "submodels": [submodel],
        "conceptDescriptions": []
    });
    let text = serde_json::to_string_pretty(&environment).unwrap_or_else(|_| "{}".to_string());
    (text, losses)
}

fn property_element(id_short: &str, value: &str) -> Json {
    json!({
        "modelType": "Property",
        "idShort": id_short,
        "valueType": "xs:string",
        "value": value
    })
}

fn section_element(node: &Node, path: &str, losses: &mut Vec<Loss>) -> Json {
    let title = slot_text(node, "title").unwrap_or_default();
    let id_short = sanitize_id_short(&title, "Section");
    if let Some(id) = &node.id {
        if sanitize_id_short(id, "Section") != *id {
            losses.push(Loss {
                path: format!("{path}.id"),
                reason: format!("the Selagraph identifier `{id}` is sanitized to the AAS idShort"),
            });
        }
    }
    for slot in node.slots.keys() {
        if !matches!(slot.as_str(), "depth" | "title") {
            losses.push(Loss {
                path: format!("{path}.{slot}"),
                reason: format!("the section slot `{slot}` has no AAS mapping; it is not carried"),
            });
        }
    }
    let mut values = Vec::new();
    let mut index = 0usize;
    for value in &node.content {
        match value {
            Value::Text(text) => {
                if text.trim().is_empty() {
                    continue;
                }
                index += 1;
                let converted = sel_inline_to_plain(
                    text.trim(),
                    "AAS JSON",
                    &format!("{path}.text[{index}]"),
                    losses,
                );
                values.push(property_element(&format!("text_{index}"), &converted));
            }
            Value::Node(child) => {
                let child_path = child_path(path, child);
                if child.slots.contains_key("depth") {
                    values.push(section_element(child, &child_path, losses));
                } else {
                    values.push(block_element(child, &child_path, losses, &mut index));
                }
            }
            _ => {}
        }
    }
    json!({
        "modelType": "SubmodelElementCollection",
        "idShort": id_short,
        "value": values
    })
}

fn block_element(node: &Node, path: &str, losses: &mut Vec<Loss>, _index: &mut usize) -> Json {
    let kind = node
        .type_value
        .rsplit('.')
        .next()
        .unwrap_or(&node.type_value);
    match kind {
        "table" => {
            losses.push(Loss {
                path: path.to_string(),
                reason:
                    "the table structure has no AAS SubmodelElement mapping; its rows are flattened to a string Property"
                        .to_string(),
            });
            let rows: Vec<String> = node.content.iter().filter_map(value_text).collect();
            let text = rows.join("\n");
            let converted = sel_inline_to_plain(&text, "AAS JSON", path, losses);
            let id_short = node
                .id
                .clone()
                .map(|id| sanitize_id_short(&id, "Table"))
                .unwrap_or_else(|| "Table".to_string());
            property_element(&id_short, &converted)
        }
        "figure" | "image" => {
            let image_path = slot_text(node, "path").unwrap_or_default();
            for slot in ["title", "alt"] {
                if node.slots.contains_key(slot) {
                    losses.push(Loss {
                        path: format!("{path}.{slot}"),
                        reason: format!(
                            "the figure `{slot}` has no AAS File attribute; it is not carried"
                        ),
                    });
                }
            }
            let id_short = node
                .id
                .clone()
                .map(|id| sanitize_id_short(&id, "Figure"))
                .or_else(|| {
                    slot_text(node, "title").map(|title| sanitize_id_short(&title, "Figure"))
                })
                .unwrap_or_else(|| "Figure".to_string());
            json!({
                "modelType": "File",
                "idShort": id_short,
                "contentType": "application/octet-stream",
                "value": image_path
            })
        }
        "code" | "verbatim" | "pseudocode" | "diagram" | "output" => {
            let surface = slot_text(node, "surface");
            if let Some(surface) = &surface {
                losses.push(Loss {
                    path: format!("{path}.surface"),
                    reason: format!(
                        "the code language `{surface}` has no AAS SubmodelElement mapping; it is not carried"
                    ),
                });
            }
            let id_short = node
                .id
                .clone()
                .map(|id| sanitize_id_short(&id, "Code"))
                .or_else(|| slot_text(node, "title").map(|title| sanitize_id_short(&title, "Code")))
                .unwrap_or_else(|| "Code".to_string());
            let text = inline::unescape_sel(&content_text(node));
            property_element(&id_short, &text)
        }
        "admonition" | "note" | "warning" | "tip" | "important" | "caution" | "example"
        | "quote" => {
            losses.push(Loss {
                path: path.to_string(),
                reason: format!(
                    "the `{}` block is mapped to a SubmodelElementCollection; its original type is not carried",
                    node.type_value
                ),
            });
            let title = slot_text(node, "title").or_else(|| slot_text(node, "kind"));
            let id_short = sanitize_id_short(title.as_deref().unwrap_or(kind), "Block");
            let mut values = Vec::new();
            let mut index = 0usize;
            for value in &node.content {
                match value {
                    Value::Text(text) if !text.trim().is_empty() => {
                        index += 1;
                        let converted = sel_inline_to_plain(
                            text.trim(),
                            "AAS JSON",
                            &format!("{path}.text[{index}]"),
                            losses,
                        );
                        values.push(property_element(&format!("text_{index}"), &converted));
                    }
                    Value::Node(child) => {
                        let child_path = child_path(path, child);
                        values.push(block_element(child, &child_path, losses, &mut index));
                    }
                    _ => {}
                }
            }
            json!({
                "modelType": "SubmodelElementCollection",
                "idShort": id_short,
                "value": values
            })
        }
        "list" => {
            let ordered = matches!(node.slots.get("ordered"), Some(Value::Boolean(true)));
            let items: Vec<String> = node.content.iter().filter_map(value_text).collect();
            let text = items
                .iter()
                .enumerate()
                .map(|(index, item)| {
                    if ordered {
                        format!("{}. {item}", index + 1)
                    } else {
                        format!("- {item}")
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
            let converted = sel_inline_to_plain(&text, "AAS JSON", path, losses);
            property_element("List", &converted)
        }
        "relaton" | "bibliographic-item" | "bibdata" => {
            losses.push(Loss {
                path: path.to_string(),
                reason:
                    "a bibliographic item has no AAS SubmodelElement mapping; its citation is flattened to a string Property"
                        .to_string(),
            });
            let mut parts = Vec::new();
            if let Some(title) = slot_text(node, "title") {
                if !title.trim().is_empty() {
                    parts.push(title);
                }
            }
            let text = content_text(node);
            if !text.trim().is_empty() {
                parts.push(text.trim().to_string());
            }
            property_element(
                &node
                    .id
                    .clone()
                    .map(|id| sanitize_id_short(&id, "Reference"))
                    .unwrap_or_else(|| "Reference".to_string()),
                &parts.join(" "),
            )
        }
        "raw" => {
            losses.push(Loss {
                path: path.to_string(),
                reason:
                    "a raw block has no AAS SubmodelElement mapping; its text is flattened to a string Property"
                        .to_string(),
            });
            property_element("Raw", &inline::unescape_sel(&content_text(node)))
        }
        "use" => property_element("Use", &content_text(node)),
        _ => {
            losses.push(Loss {
                path: path.to_string(),
                reason: format!(
                    "the node type `{}` is mapped to a SubmodelElementCollection; its original type and slots are not carried",
                    node.type_value
                ),
            });
            let id_short = node
                .id
                .clone()
                .map(|id| sanitize_id_short(&id, "Block"))
                .or_else(|| {
                    slot_text(node, "title").map(|title| sanitize_id_short(&title, "Block"))
                })
                .unwrap_or_else(|| "Block".to_string());
            let mut values = Vec::new();
            let mut index = 0usize;
            for value in &node.content {
                match value {
                    Value::Text(text) if !text.trim().is_empty() => {
                        index += 1;
                        let converted = sel_inline_to_plain(
                            text.trim(),
                            "AAS JSON",
                            &format!("{path}.text[{index}]"),
                            losses,
                        );
                        values.push(property_element(&format!("text_{index}"), &converted));
                    }
                    Value::Node(child) => {
                        let child_path = child_path(path, child);
                        values.push(block_element(child, &child_path, losses, &mut index));
                    }
                    _ => {}
                }
            }
            json!({
                "modelType": "SubmodelElementCollection",
                "idShort": id_short,
                "value": values
            })
        }
    }
}
