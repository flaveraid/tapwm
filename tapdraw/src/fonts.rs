//! Finds fonts, and has all names that are written in a font share its file.

use std::{fs, sync::Arc};

use resvg::usvg::{
    fontdb::{Database, FaceInfo, Source, ID},
    FontResolver,
};

/// Picks the same fonts as usvg does, but reads the file of each only once. usvg alone reads it
/// for every single name, which takes longer than all the rest of laying out a name.
///
/// The files are in the list of fonts that comes with the laid out name. Using that list for the
/// next name is what keeps them.
pub fn shared() -> FontResolver<'static> {
    let FontResolver {
        select_font,
        select_fallback,
    } = FontResolver::default();
    FontResolver {
        select_font: Box::new(move |font, fonts| {
            let id = select_font(font, fonts)?;
            Some(read(fonts, id))
        }),
        select_fallback: Box::new(move |letter, tried, fonts| {
            let id = select_fallback(letter, tried, fonts)?;
            Some(read(fonts, id))
        }),
    }
}

/// Have the file of a font in memory, for all fonts that are in it. Returns the new ID of the font.
fn read(fonts: &mut Arc<Database>, id: ID) -> ID {
    let Some(Source::File(path)) = fonts.face(id).map(|face| face.source.clone()) else {
        return id;
    };
    let Ok(file) = fs::read(&path) else {
        return id;
    };
    let source = Source::Binary(Arc::new(file));
    let is_in_file = |face: &&FaceInfo| matches!(&face.source, Source::File(of) if *of == path);
    let faces: Vec<FaceInfo> = fonts.faces().filter(is_in_file).cloned().collect();
    let fonts = Arc::make_mut(fonts);
    let mut new_id = id;
    for face in faces {
        let old_id = face.id;
        let source = source.clone();
        // It gets the place of the old one, so the order in which fonts are tried stays.
        fonts.remove_face(old_id);
        let pushed = fonts.push_face_info(FaceInfo { source, ..face });
        if old_id == id {
            new_id = pushed;
        }
    }
    new_id
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_a_font_changes_nothing_else() {
        let mut fonts = Database::new();
        fonts.load_system_fonts();
        let mut fonts = Arc::new(fonts);
        let names = |fonts: &Database| -> Vec<String> {
            let faces = fonts.faces();
            faces.map(|face| face.post_script_name.clone()).collect()
        };
        let before = names(&fonts);
        for place in 0..fonts.len() {
            let old = fonts.faces().nth(place).unwrap().clone();
            let id = read(&mut fonts, old.id);
            let new = fonts.face(id).unwrap();
            assert!(matches!(new.source, Source::Binary(_)));
            assert_eq!((&new.families, new.index), (&old.families, old.index));
            // It is there now, also for the others in the same file.
            assert_eq!(read(&mut fonts, id), id);
        }
        assert_eq!(names(&fonts), before);
    }
}
