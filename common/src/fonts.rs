//! The fonts a drawing's text is set in, the same where the user sees it and where the model does.
use fontdb::Database;

/// The fonts of this computer, and one that comes along where they may be missing. Reading them takes a moment: load
/// them once.
pub fn load() -> Database {
    let mut db = Database::new();
    db.load_system_fonts();
    if cfg!(target_os = "macos") {
        // LastResort claims every character. A single missing emoji can
        // otherwise make the shaper replace the whole run with boxes.
        let mut faces: Vec<_> = db.faces().filter(|face| face.post_script_name != "LastResort").cloned().collect();
        // The fallback search visits faces in insertion order. Try the
        // system emoji font before scanning the rest of the collection.
        faces.sort_by_key(|face| !face.post_script_name.starts_with("AppleColorEmoji"));
        db = Database::new();
        for face in faces {
            db.push_face_info(face);
        }
        db.set_sans_serif_family("Helvetica");
        db.set_serif_family("Times");
        db.set_monospace_family("Menlo");
    } else {
        // Arial, the default sans-serif here, is not installed everywhere.
        db.load_font_data(include_bytes!("../../desktop/assets/geist.ttf").to_vec());
        db.set_sans_serif_family("Geist");
    }
    db
}
