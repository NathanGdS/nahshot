//! Tauri commands behind the gallery window. Every one returns the error as a
//! message string, and every mutation emits `library-changed`.

use crate::capture_flow::copy_to_clipboard;
use crate::state::{emit_library_changed, AppState};
use crate::windows;
use log::warn;
use nahshot_core::library::Library;
use nahshot_core::model::{Filter, Print, PrintId, Query, SortOrder};
use nahshot_core::ThumbCache;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::PoisonError;
use tauri::{AppHandle, Manager};

/// A print as the gallery sees it: the print plus the path of its thumbnail.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrintDto {
    #[serde(flatten)]
    pub print: Print,
    /// Cached thumbnail file; `None` until [`ensure_thumbs`] has built it.
    pub thumb: Option<String>,
}

/// A thumbnail built by [`ensure_thumbs`].
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThumbDto {
    pub id: PrintId,
    /// Thumbnail file (the full image if no thumbnail could be made).
    pub thumb: String,
}

/// Contents of the gallery's sidebar.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sidebar {
    pub albums: Vec<String>,
    pub tags: Vec<String>,
    /// Number of prints in the library.
    pub total: usize,
    /// Number of favorite prints.
    pub favorites: usize,
}

/// A command's outcome; the error is a message for the UI.
pub(crate) type CmdResult<T> = Result<T, String>;

/// Runs `f` on a blocking worker, so slow disk work never stalls IPC or the main thread.
pub(crate) async fn blocking<T, F>(app: AppHandle, f: F) -> CmdResult<T>
where
    T: Send + 'static,
    F: FnOnce(&AppHandle, &AppState) -> CmdResult<T> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(move || f(&app, &app.state::<AppState>()))
        .await
        .map_err(|e| e.to_string())?
}

/// Runs `f` with the library locked.
fn with_lib<T>(
    state: &AppState,
    f: impl FnOnce(&Library) -> nahshot_core::Result<T>,
) -> CmdResult<T> {
    let lib = state.lib.lock().unwrap_or_else(PoisonError::into_inner);
    f(&lib).map_err(|e| e.to_string())
}

/// Runs a library mutation on a worker, then tells every window about it.
async fn mutate<T, F>(app: AppHandle, f: F) -> CmdResult<T>
where
    T: Send + 'static,
    F: FnOnce(&Library) -> nahshot_core::Result<T> + Send + 'static,
{
    blocking(app, |app, state| {
        let out = with_lib(state, f);
        emit_library_changed(app);
        out
    })
    .await
}

/// Pairs a print with its thumbnail if one is already cached; never builds one.
fn to_dto(thumbs: &ThumbCache, print: Print) -> PrintDto {
    PrintDto {
        thumb: thumbs
            .cached(&print.path)
            .map(|t| t.to_string_lossy().into_owned()),
        print,
    }
}

/// Builds the thumbnail of `path`, falling back to the full image on failure.
fn build_thumb(thumbs: &ThumbCache, path: &Path) -> PathBuf {
    thumbs.get_or_create(path).unwrap_or_else(|e| {
        warn!("thumbnail for {}: {e}", path.display());
        path.to_path_buf()
    })
}

/// Maps `items` with `f` on every core, keeping their order.
fn par_map<T: Send, U: Send>(items: Vec<T>, f: impl Fn(T) -> U + Sync) -> Vec<U> {
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get());
    let chunk = items.len().div_ceil(workers).max(1);
    let mut items = items.into_iter();
    let chunks = std::iter::from_fn(|| {
        let c: Vec<T> = items.by_ref().take(chunk).collect();
        (!c.is_empty()).then_some(c)
    });
    let f = &f;
    std::thread::scope(|s| {
        let handles: Vec<_> = chunks
            .map(|c| s.spawn(move || c.into_iter().map(f).collect::<Vec<_>>()))
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().expect("worker panicked"))
            .collect()
    })
}

/// Runs a gallery query. Returns at once: only thumbnails already cached are
/// included, the gallery asks for the rest with [`ensure_thumbs`].
#[tauri::command]
pub async fn list_prints(app: AppHandle, query: Query) -> CmdResult<Vec<PrintDto>> {
    blocking(app, move |_, state| {
        let prints = with_lib(state, |lib| lib.query(&query))?;
        Ok(prints
            .into_iter()
            .map(|p| to_dto(&state.thumbs, p))
            .collect())
    })
    .await
}

/// Builds (or finds) the thumbnails of `ids` on every core. Unknown ids are skipped;
/// the library lock is only held to look the paths up.
#[tauri::command]
pub async fn ensure_thumbs(app: AppHandle, ids: Vec<PrintId>) -> CmdResult<Vec<ThumbDto>> {
    blocking(app, move |_, state| {
        let found = with_lib(state, |lib| {
            Ok(ids
                .iter()
                .filter_map(|&id| lib.get(id).ok().map(|p| (id, p.path)))
                .collect::<Vec<_>>())
        })?;
        Ok(par_map(found, |(id, path)| ThumbDto {
            id,
            thumb: build_thumb(&state.thumbs, &path)
                .to_string_lossy()
                .into_owned(),
        }))
    })
    .await
}

/// Albums, tags and counters for the sidebar.
#[tauri::command]
pub async fn get_sidebar(app: AppHandle) -> CmdResult<Sidebar> {
    blocking(app, |_, state| {
        with_lib(state, |lib| {
            let count = |filter| {
                lib.query(&Query {
                    filter,
                    search: None,
                    order: SortOrder::OldestFirst,
                })
                .map(|v| v.len())
            };
            Ok(Sidebar {
                albums: lib.albums()?,
                tags: lib.tags()?,
                total: count(Filter::All)?,
                favorites: count(Filter::Favorites)?,
            })
        })
    })
    .await
}

/// Renames a print's file to `<stem>.png`.
#[tauri::command]
pub async fn rename_print(app: AppHandle, id: PrintId, stem: String) -> CmdResult<PrintDto> {
    blocking(app, move |app, state| {
        let print = with_lib(state, |lib| lib.rename(id, &stem));
        emit_library_changed(app);
        Ok(to_dto(&state.thumbs, print?))
    })
    .await
}

/// Marks or unmarks prints as favorite.
#[tauri::command]
pub async fn set_favorite(app: AppHandle, ids: Vec<PrintId>, value: bool) -> CmdResult<()> {
    mutate(app, move |lib| lib.set_favorite(&ids, value)).await
}

/// Attaches a tag to prints.
#[tauri::command]
pub async fn add_tag(app: AppHandle, ids: Vec<PrintId>, tag: String) -> CmdResult<()> {
    mutate(app, move |lib| lib.add_tag(&ids, &tag)).await
}

/// Detaches a tag from a print.
#[tauri::command]
pub async fn remove_tag(app: AppHandle, id: PrintId, tag: String) -> CmdResult<()> {
    mutate(app, move |lib| lib.remove_tag(id, &tag)).await
}

/// Creates an album folder; returns its final name.
#[tauri::command]
pub async fn create_album(app: AppHandle, name: String) -> CmdResult<String> {
    mutate(app, move |lib| lib.create_album(&name)).await
}

/// Renames an album folder; returns its final name.
#[tauri::command]
pub async fn rename_album(app: AppHandle, old: String, new: String) -> CmdResult<String> {
    mutate(app, move |lib| lib.rename_album(&old, &new)).await
}

/// Dissolves an album, sending its prints back to their month folders.
#[tauri::command]
pub async fn delete_album(app: AppHandle, name: String) -> CmdResult<()> {
    mutate(app, move |lib| lib.delete_album(&name)).await
}

/// Moves prints into an album folder.
#[tauri::command]
pub async fn move_to_album(app: AppHandle, ids: Vec<PrintId>, album: String) -> CmdResult<()> {
    mutate(app, move |lib| lib.move_to_album(&ids, &album)).await
}

/// Takes prints out of their album.
#[tauri::command]
pub async fn remove_from_album(app: AppHandle, ids: Vec<PrintId>) -> CmdResult<()> {
    mutate(app, move |lib| lib.remove_from_album(&ids)).await
}

/// Sends prints to the Recycle Bin.
#[tauri::command]
pub async fn delete_prints(app: AppHandle, ids: Vec<PrintId>) -> CmdResult<()> {
    mutate(app, move |lib| lib.delete(&ids)).await
}

/// Copies a print's image to the clipboard.
#[tauri::command]
pub async fn copy_print(app: AppHandle, id: PrintId) -> CmdResult<()> {
    blocking(app, move |_, state| {
        let path = with_lib(state, |lib| lib.get(id))?.path;
        let img = image::open(&path).map_err(|e| e.to_string())?.to_rgba8();
        copy_to_clipboard(&img).map_err(|e| e.to_string())
    })
    .await
}

/// Shows a print selected in the system file manager.
#[tauri::command]
pub async fn reveal_print(app: AppHandle, id: PrintId) -> CmdResult<()> {
    blocking(app, move |_, state| {
        let path = with_lib(state, |lib| lib.get(id))?.path;
        reveal(&path).map_err(|e| e.to_string())
    })
    .await
}

/// Opens a new Explorer window with `path` selected.
#[cfg(windows)]
fn reveal(path: &Path) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    // Explorer wants `/select,"<path>"` verbatim, which std's quoting would mangle.
    // Its exit code is meaningless (1 even on success), so only spawning is checked.
    Command::new("explorer.exe")
        .raw_arg(format!("/select,\"{}\"", path.display()))
        .spawn()
        .map(drop)
}

/// Selects `path` in a Finder window.
#[cfg(target_os = "macos")]
fn reveal(path: &Path) -> std::io::Result<()> {
    Command::new("open").arg("-R").arg(path).spawn().map(drop)
}

/// Asks the file manager over D-Bus (FileManager1, which Nautilus, Dolphin, Nemo
/// and others implement) to select `path`; without one, opens its folder instead.
#[cfg(not(any(windows, target_os = "macos")))]
fn reveal(path: &Path) -> std::io::Result<()> {
    let selected = Command::new("dbus-send")
        .args([
            "--session",
            "--print-reply",
            "--dest=org.freedesktop.FileManager1",
            "--type=method_call",
            "/org/freedesktop/FileManager1",
            "org.freedesktop.FileManager1.ShowItems",
        ])
        .arg(format!("array:string:{}", file_uri(path)))
        .arg("string:")
        .output()
        .is_ok_and(|o| o.status.success());
    if selected {
        return Ok(());
    }
    let folder = path.parent().unwrap_or(path);
    Command::new("xdg-open").arg(folder).spawn().map(drop)
}

/// `file://` URI of an absolute path, percent-encoding all but unreserved bytes and `/`.
#[cfg(not(any(windows, target_os = "macos")))]
fn file_uri(path: &Path) -> String {
    use std::fmt::Write;
    use std::os::unix::ffi::OsStrExt;
    let mut uri = String::from("file://");
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            uri.push(char::from(b));
        } else {
            let _ = write!(uri, "%{b:02X}");
        }
    }
    uri
}

/// Opens (or focuses) the settings window. Async because creating a window from a
/// synchronous command deadlocks on Windows.
#[tauri::command]
pub async fn open_settings(app: AppHandle) {
    windows::open_settings(&app);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(not(any(windows, target_os = "macos")))]
    fn file_uris_escape_what_a_uri_cannot_hold() {
        assert_eq!(
            file_uri(Path::new("/home/a b/prints/ação,1.png")),
            "file:///home/a%20b/prints/a%C3%A7%C3%A3o%2C1.png"
        );
    }
    use chrono::NaiveDate;

    #[test]
    fn query_deserializes_from_ui_shape() {
        let q: Query = serde_json::from_str(
            r#"{"filter":{"kind":"album","value":"Bugs"},"search":null,"order":"newestFirst"}"#,
        )
        .unwrap();
        assert_eq!(q.filter, Filter::Album("Bugs".into()));
        assert_eq!(q.order, SortOrder::NewestFirst);
        assert_eq!(q.search, None);
    }

    #[test]
    fn unit_filters_deserialize_without_value() {
        let q: Query = serde_json::from_str(
            r#"{"filter":{"kind":"favorites"},"search":"bug","order":"oldestFirst"}"#,
        )
        .unwrap();
        assert_eq!(q.filter, Filter::Favorites);
        assert_eq!(q.search.as_deref(), Some("bug"));
        assert_eq!(q.order, SortOrder::OldestFirst);
    }

    #[test]
    fn print_dto_flattens_print_with_thumb() {
        let print = Print {
            id: PrintId(7),
            path: PathBuf::from(r"C:\p\a.png"),
            file_name: "a.png".into(),
            captured_at: NaiveDate::from_ymd_opt(2026, 11, 4)
                .unwrap()
                .and_hms_opt(9, 0, 0)
                .unwrap(),
            favorite: true,
            album: None,
            tags: vec!["x".into()],
        };
        let dto = PrintDto {
            print,
            thumb: Some(r"C:\t\1.jpg".into()),
        };
        let v = serde_json::to_value(&dto).unwrap();
        assert_eq!(v["id"], 7);
        assert_eq!(v["capturedAt"], "2026-11-04T09:00:00");
        assert_eq!(v["fileName"], "a.png");
        assert_eq!(v["thumb"], r"C:\t\1.jpg");
    }

    #[test]
    fn par_map_keeps_order() {
        let out = par_map((0..100).collect(), |n: i32| n * 2);
        assert_eq!(out, (0..100).map(|n| n * 2).collect::<Vec<_>>());
        assert!(par_map(Vec::<i32>::new(), |n| n).is_empty());
    }
}
