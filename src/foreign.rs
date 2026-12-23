//! Lets a dialog belong to a window of another program, as those of portals do (the
//! xdg-foreign protocol).
//!
//! Smithay has version 2 of this, but GTK 3 only knows version 1, and with it the usual
//! file dialog. An app and a portal need not use the same version, so both share one list.

use std::{fs::File, io::Read};

use smithay::{
    reexports::{
        wayland_protocols::xdg::foreign::{zv1::server as v1, zv2::server as v2},
        wayland_server::{
            backend::ClientId, protocol::wl_surface::WlSurface, Client, DataInit, Dispatch,
            DisplayHandle, GlobalDispatch, New, Resource,
        },
    },
    wayland::{
        compositor::with_states,
        shell::{is_valid_parent, xdg::XdgToplevelSurfaceData},
    },
};
use tracing::warn;

use crate::state::App;
use v1::{
    zxdg_exported_v1::ZxdgExportedV1,
    zxdg_exporter_v1::{self, ZxdgExporterV1},
    zxdg_imported_v1::{self, ZxdgImportedV1},
    zxdg_importer_v1::{self, ZxdgImporterV1},
};
use v2::{
    zxdg_exported_v2::ZxdgExportedV2,
    zxdg_exporter_v2::{self, ZxdgExporterV2},
    zxdg_imported_v2::{self, ZxdgImportedV2},
    zxdg_importer_v2::{self, ZxdgImporterV2},
};

/// Names a window to other programs. Whoever knows it can put dialogs over the window.
#[derive(Debug, Clone, PartialEq)]
pub struct Handle(String);

impl Handle {
    /// One that nobody can guess.
    fn new() -> std::io::Result<Self> {
        let mut bytes = [0; 16];
        File::open("/dev/urandom")?.read_exact(&mut bytes)?;
        Ok(Self(bytes.iter().map(|b| format!("{b:02x}")).collect()))
    }
}

#[derive(Debug)]
enum Imported {
    V1(ZxdgImportedV1),
    V2(ZxdgImportedV2),
}

#[derive(Debug)]
struct Import {
    imported: Imported,
    handle: Handle,
    /// The dialogs that it put over the window.
    children: Vec<WlSurface>,
}

#[derive(Debug, Default)]
pub struct Foreign {
    exports: Vec<(Handle, WlSurface)>,
    imports: Vec<Import>,
}

impl Foreign {
    pub fn create_globals(display: &DisplayHandle) {
        display.create_global::<App, ZxdgExporterV1, _>(1, ());
        display.create_global::<App, ZxdgImporterV1, _>(1, ());
        display.create_global::<App, ZxdgExporterV2, _>(1, ());
        display.create_global::<App, ZxdgImporterV2, _>(1, ());
    }

    fn exported(&self, handle: &Handle) -> Option<&WlSurface> {
        let mut exports = self.exports.iter();
        exports
            .find(|(h, _)| h == handle)
            .map(|(_, surface)| surface)
    }
}

impl App {
    fn export(&mut self, surface: WlSurface) -> Handle {
        let handle = Handle::new().unwrap_or_else(|err| {
            // Nobody can import this one, because it is not in the list.
            warn!(%err, "could not name a window for other programs");
            Handle(String::new())
        });
        if !handle.0.is_empty() {
            self.foreign.exports.push((handle.clone(), surface));
        }
        handle
    }

    /// The app no longer lets others use its window.
    fn end_export(&mut self, handle: &Handle) {
        let parent = self.foreign.exported(handle).cloned();
        self.foreign.exports.retain(|(h, _)| h != handle);
        let imports = std::mem::take(&mut self.foreign.imports);
        let (ended, rest) = imports.into_iter().partition(|i| i.handle == *handle);
        self.foreign.imports = rest;
        for import in ended {
            match &import.imported {
                Imported::V1(imported) => imported.destroyed(),
                Imported::V2(imported) => imported.destroyed(),
            }
            release(&import, parent.as_ref());
        }
    }

    fn import(&mut self, imported: Imported, handle: Handle) {
        if self.foreign.exported(&handle).is_some() {
            self.foreign.imports.push(Import {
                imported,
                handle,
                children: Vec::new(),
            });
            return;
        }
        match imported {
            Imported::V1(imported) => imported.destroyed(),
            Imported::V2(imported) => imported.destroyed(),
        }
    }

    fn end_import(&mut self, is_it: impl Fn(&Imported) -> bool) {
        let mut imports = self.foreign.imports.iter();
        if let Some(index) = imports.position(|import| is_it(&import.imported)) {
            let import = self.foreign.imports.swap_remove(index);
            release(&import, self.foreign.exported(&import.handle));
        }
    }

    /// Returns false if that window cannot be a dialog of the imported one.
    fn set_foreign_parent(&mut self, is_it: impl Fn(&Imported) -> bool, child: WlSurface) -> bool {
        let mut imports = self.foreign.imports.iter_mut();
        let Some(import) = imports.find(|import| is_it(&import.imported)) else {
            // The window is gone, which the program will find out soon.
            return true;
        };
        let mut exports = self.foreign.exports.iter();
        let Some((_, parent)) = exports.find(|(h, _)| *h == import.handle) else {
            return true;
        };
        if !is_valid_parent(&child, parent) || !set_parent(&child, Some(parent)) {
            return false;
        }
        import.children.push(child.clone());
        self.reconsider_float(&child);
        true
    }
}

/// Returns false if it is not a normal window.
fn set_parent(child: &WlSurface, parent: Option<&WlSurface>) -> bool {
    with_states(child, |states| {
        let data = states.data_map.get::<XdgToplevelSurfaceData>();
        let data = data.and_then(|data| data.lock().ok());
        data.map(|mut data| data.parent = parent.cloned()).is_some()
    })
}

/// The dialogs no longer belong to the window, unless they have another one by now.
fn release(import: &Import, parent: Option<&WlSurface>) {
    for child in &import.children {
        let current = with_states(child, |states| {
            let data = states.data_map.get::<XdgToplevelSurfaceData>()?;
            data.lock().ok()?.parent.clone()
        });
        if current.is_some() && current.as_ref() == parent {
            set_parent(child, None);
        }
    }
}

/// The two versions only differ in names, and in what they say about mistakes.
macro_rules! version {
    (
        $version:ident, $exporter:ident :: $Exporter:ident :: $Export:ident,
        $importer:ident :: $Importer:ident :: $Import:ident,
        $Exported:ident, $imported:ident :: $Imported:ident, $refuse:expr
    ) => {
        impl GlobalDispatch<$Exporter, ()> for App {
            fn bind(
                _app: &mut Self,
                _display: &DisplayHandle,
                _client: &Client,
                resource: New<$Exporter>,
                _data: &(),
                data_init: &mut DataInit<'_, Self>,
            ) {
                data_init.init(resource, ());
            }
        }

        impl GlobalDispatch<$Importer, ()> for App {
            fn bind(
                _app: &mut Self,
                _display: &DisplayHandle,
                _client: &Client,
                resource: New<$Importer>,
                _data: &(),
                data_init: &mut DataInit<'_, Self>,
            ) {
                data_init.init(resource, ());
            }
        }

        impl Dispatch<$Exporter, ()> for App {
            fn request(
                app: &mut Self,
                _client: &Client,
                _resource: &$Exporter,
                request: $exporter::Request,
                _data: &(),
                _display: &DisplayHandle,
                data_init: &mut DataInit<'_, Self>,
            ) {
                if let $exporter::Request::$Export { id, surface } = request {
                    let handle = app.export(surface);
                    let exported = data_init.init(id, handle.clone());
                    exported.handle(handle.0);
                }
            }
        }

        impl Dispatch<$Exported, Handle> for App {
            fn request(
                _app: &mut Self,
                _client: &Client,
                _resource: &$Exported,
                _request: <$Exported as Resource>::Request,
                _handle: &Handle,
                _display: &DisplayHandle,
                _data_init: &mut DataInit<'_, Self>,
            ) {
                // The only one is to destroy it.
            }

            fn destroyed(app: &mut Self, _: ClientId, _resource: &$Exported, handle: &Handle) {
                app.end_export(handle);
            }
        }

        impl Dispatch<$Importer, ()> for App {
            fn request(
                app: &mut Self,
                _client: &Client,
                _resource: &$Importer,
                request: $importer::Request,
                _data: &(),
                _display: &DisplayHandle,
                data_init: &mut DataInit<'_, Self>,
            ) {
                if let $importer::Request::$Import { id, handle } = request {
                    let imported = data_init.init(id, ());
                    app.import(Imported::$version(imported), Handle(handle));
                }
            }
        }

        impl Dispatch<$Imported, ()> for App {
            fn request(
                app: &mut Self,
                _client: &Client,
                resource: &$Imported,
                request: $imported::Request,
                _data: &(),
                _display: &DisplayHandle,
                _data_init: &mut DataInit<'_, Self>,
            ) {
                if let $imported::Request::SetParentOf { surface } = request {
                    let is_it = |i: &Imported| matches!(i, Imported::$version(i) if i == resource);
                    if !app.set_foreign_parent(is_it, surface) {
                        $refuse(resource);
                    }
                }
            }

            fn destroyed(app: &mut Self, _: ClientId, resource: &$Imported, _data: &()) {
                app.end_import(|i| matches!(i, Imported::$version(i) if i == resource));
            }
        }
    };
}

version!(
    V1,
    zxdg_exporter_v1::ZxdgExporterV1::Export,
    zxdg_importer_v1::ZxdgImporterV1::Import,
    ZxdgExportedV1,
    zxdg_imported_v1::ZxdgImportedV1,
    // This version has no errors.
    |_: &ZxdgImportedV1| ()
);

version!(
    V2,
    zxdg_exporter_v2::ZxdgExporterV2::ExportToplevel,
    zxdg_importer_v2::ZxdgImporterV2::ImportToplevel,
    ZxdgExportedV2,
    zxdg_imported_v2::ZxdgImportedV2,
    |imported: &ZxdgImportedV2| imported.post_error(
        zxdg_imported_v2::Error::InvalidSurface,
        "this cannot be a dialog of that window"
    )
);
