//! Whose is a file in the folder of phpMyAdmin or Adminer? Those are sites like others: somebody can have put a theme, a
//! config.footer.inc.php, a page or a whole project in there. An update and a removal take only what came with the tool.

use crate::change::on_disk;
use crate::fetch::{delete, make_folder, rename};
use crate::files;
use std::collections::BTreeSet;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// What phpMyAdmin 4.9 to 5.2 have in their folder.
const PHPMYADMIN: &str = "
.rtlcssrc.json CONTRIBUTING.md ChangeLog LICENSE README ajax.php babel.config.json browse_foreigners.php changelog.php
chk_rel.php composer.json composer.lock config.sample.inc.php db_central_columns.php db_datadict.php db_designer.php
db_events.php db_export.php db_import.php db_multi_table_query.php db_operations.php db_qbe.php db_routines.php db_search.php
db_sql.php db_sql_autocomplete.php db_sql_format.php db_structure.php db_tracking.php db_triggers.php doc error_report.php
examples export.php favicon.ico gis_data_editor.php import.php import_status.php index.php js libraries license.php lint.php
locale logout.php navigation.php normalization.php package.json phpinfo.php phpmyadmin.css.php prefs_forms.php
prefs_manage.php prefs_twofactor.php print.css robots.txt schema_export.php server_binlog.php server_collations.php
server_databases.php server_engines.php server_export.php server_import.php server_plugins.php server_privileges.php
server_replication.php server_sql.php server_status.php server_status_advisor.php server_status_monitor.php
server_status_processes.php server_status_queries.php server_status_variables.php server_user_groups.php
server_variables.php services.yml services_controllers.yml setup show_config_errors.php sql sql.php tbl_addfield.php
tbl_change.php tbl_chart.php tbl_create.php tbl_export.php tbl_find_replace.php tbl_get_field.php
tbl_gis_visualization.php tbl_import.php tbl_indexes.php tbl_operations.php tbl_recent_favorite.php tbl_relation.php
tbl_replace.php tbl_row_action.php tbl_select.php tbl_sql.php tbl_structure.php tbl_tracking.php tbl_triggers.php
tbl_zoom_select.php templates themes themes.php transformation_overview.php transformation_wrapper.php url.php
user_password.php vendor version_check.php view_create.php view_operations.php yarn.lock
themes/bootstrap themes/dot.gif themes/metro themes/original themes/pmahomme themes/svg_gradient.php";
/// What BHServe and phpMyAdmin itself make there.
const MADE: &str = "config.inc.php bhserve-signon.php bhserve-logout.php tmp";
/// Nobody's: ours, and what macOS and Windows leave in a folder somebody looked at.
const NOTHING: &str = ".bhserve-files .bhserve-files.new .DS_Store Thumbs.db desktop.ini";
/// All files a download brought, one per line. Empty: the tool is gone from here, and what is left is the user's.
const LIST: &str = ".bhserve-files";

/// `JS` and `js` are two folders on Linux only.
fn plain(path: &str) -> String {
    if cfg!(any(windows, target_os = "macos")) { path.to_lowercase() } else { path.into() }
}
fn is_there(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("{} can't be looked at: {e}", path.display())),
    }
}
/// Not through a link: behind it is another folder of the user.
fn is_folder(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}
fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink())
}
fn inside(folder: &Path) -> Result<Vec<PathBuf>, String> {
    let failed = |e: std::io::Error| format!("{} can't be read: {e}", folder.display());
    fs::read_dir(folder).map_err(failed)?.map(|f| f.map(|f| f.path()).map_err(failed)).collect()
}

/// What of phpMyAdmin there can be in a folder.
struct Known {
    files: Option<BTreeSet<String>>,
    /// Without a list (made by BHServe up to 3.0): what the new release has is no file of the user either.
    new: BTreeSet<String>,
}
enum Whose {
    Tool,
    User,
    /// A folder of phpMyAdmin that can have files of the user in it.
    Look,
}
impl Known {
    fn list(dir: &Path) -> Option<BTreeSet<String>> {
        files::text(dir.join(LIST)).map(|t| t.lines().map(plain).collect())
    }
    /// `new`: the copy that takes its place.
    fn of(dir: &Path, new: Option<&Path>) -> Known {
        // It is in the name of a file.
        let release = |d: &Path| inside(d).ok()?.into_iter().filter_map(|f| f.file_name()?.to_str().map(str::to_string)).find(|n| n.starts_with("RELEASE-DATE-"));
        let of_new = new.and_then(Known::list);
        let same = new.is_some_and(|n| release(n).is_some() && release(n) == release(dir));
        Known { files: Known::list(dir).or_else(|| of_new.clone().filter(|_| same)), new: of_new.unwrap_or_default() }
    }
    /// `path`: from phpMyAdmin's folder on, with /.
    fn whose(&self, path: &str, folder: bool) -> Whose {
        let path = plain(path);
        let has = |all: &str| all.split_whitespace().any(|n| plain(n) == path);
        let holds = |all: &BTreeSet<String>| all.range(format!("{path}/")..).next().is_some_and(|f| f.starts_with(&format!("{path}/")));
        match &self.files {
            _ if has(NOTHING) => Whose::Tool,
            Some(all) if all.is_empty() => Whose::User,
            _ if has(MADE) => Whose::Tool,
            Some(all) if folder => if holds(all) { Whose::Look } else { Whose::User },
            Some(all) => if all.contains(&path) { Whose::Tool } else { Whose::User },
            None if path == "themes" && folder => Whose::Look,
            None if has(PHPMYADMIN) || path.starts_with(&plain("RELEASE-DATE-")) => Whose::Tool,
            None if self.new.contains(&path) || (folder && holds(&self.new)) => Whose::Tool,
            None => Whose::User,
        }
    }
    /// The user's own in `dir`, from there on: a whole folder counts as one.
    fn users(&self, dir: &Path) -> Result<Vec<PathBuf>, String> {
        let (mut found, mut folders) = (Vec::new(), vec![dir.to_path_buf()]);
        while let Some(folder) = folders.pop().filter(|f| is_folder(f)) {
            for path in inside(&folder)? {
                let from = path.strip_prefix(dir).map_err(|e| e.to_string())?.to_path_buf();
                match self.whose(&text_of(&from), is_folder(&path)) {
                    Whose::Tool => {}
                    Whose::User => found.push(from),
                    Whose::Look => folders.push(path),
                }
            }
        }
        Ok(found)
    }
}
fn text_of(path: &Path) -> String {
    path.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}
/// Every file in there but `without` and what is in it. A folder with nothing in it: with a / at its end.
fn all_files(dir: &Path, without: &[PathBuf]) -> Result<String, String> {
    let (mut found, mut folders) = (Vec::new(), vec![dir.to_path_buf()]);
    while let Some(folder) = folders.pop() {
        let all = inside(&folder)?;
        if let Some(from) = folder.strip_prefix(dir).ok().filter(|f| all.is_empty() && *f != Path::new("")) {
            found.push(format!("{}/", text_of(from)));
        }
        for path in all {
            let from = path.strip_prefix(dir).map_err(|e| e.to_string())?;
            if without.iter().any(|w| w == from) {
            } else if is_folder(&path) {
                folders.push(path);
            } else {
                found.push(text_of(from));
            }
        }
    }
    found.sort();
    Ok(found.join("\n"))
}
/// Whole or not at all: an empty one means something.
fn write_list(dir: &Path, text: &str) -> Result<(), String> {
    let (list, new) = (dir.join(LIST), dir.join(".bhserve-files.new"));
    fs::write(&new, text).map_err(|e| format!("could not write {}: {e}", new.display()))?;
    on_disk(&new);
    rename(&new, &list)
}

/// Write down what a new copy of phpMyAdmin consists of.
pub fn note(new: &Path) -> Result<(), String> {
    write_list(new, &all_files(new, &[])?)
}
/// What a removal left: everything in it is the user's, whatever it is called.
pub fn only_users_files(dir: &Path) -> bool {
    files::text(dir.join(LIST)).is_some_and(|t| t.is_empty())
}
pub fn has_phpmyadmin(dir: &Path) -> bool {
    dir.join("index.php").is_file() && !only_users_files(dir)
}
/// Did BHServe make this folder, even if only files of the user are left in it?
#[cfg_attr(not(windows), allow(dead_code))]
pub fn is_phpmyadmins(dir: &Path) -> bool {
    !is_link(dir) && (dir.join("config.sample.inc.php").is_file() || dir.join(LIST).is_file())
}

/// On Windows PHP or a virus scanner can have a file open for a moment.
fn gone(path: &Path) -> Result<(), String> {
    let mut tries = if cfg!(windows) { 5 } else { 0 };
    loop {
        match delete(path) {
            Err(_) if tries > 0 => {
                tries -= 1;
                std::thread::sleep(std::time::Duration::from_millis(400));
            }
            done => return done,
        }
    }
}

/// After an update: the user's own out of the old folder into the new one.
pub fn bring_along(old: &Path, new: &Path) -> Result<(), String> {
    for path in Known::of(old, Some(new)).users(old)? {
        let to = new.join(&path);
        make_folder(to.parent())?;
        bring(&old.join(&path), &to)?;
    }
    Ok(())
}
/// Two of the same name: a file of the new release, or one the user made since an update that was cut off. Both stay.
fn bring(from: &Path, to: &Path) -> Result<(), String> {
    if !is_there(to)? {
        return rename(from, to);
    }
    if is_folder(from) && is_folder(to) {
        return inside(from)?.iter().try_for_each(|f| f.file_name().map_or(Ok(()), |name| bring(f, &to.join(name))));
    }
    if files::bytes(from).is_ok_and(|a| files::bytes(to).is_ok_and(|b| a == b)) {
        return Ok(());
    }
    // The end of the name stays: nginx would show the text of a .php.old.
    let name = to.file_name().unwrap_or_default().to_string_lossy().into_owned();
    for number in 1.. {
        let other = to.with_file_name(if number == 1 { format!("old-{name}") } else { format!("old-{number}-{name}") });
        if !is_there(&other)? {
            return rename(from, &other);
        }
    }
    Ok(())
}

/// phpMyAdmin goes. True: something of the user is left, and so is the folder.
pub fn remove_phpmyadmin(dir: &Path) -> Result<bool, String> {
    if is_link(dir) {
        return gone(dir).map(|()| false);
    }
    let stays = Known::of(dir, None).users(dir)?;
    if stays.is_empty() {
        return gone(dir).map(|()| false);
    }
    // A removal that is cut off still knows the files the next time.
    write_list(dir, &all_files(dir, &stays)?)?;
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for path in inside(&folder)? {
            let from = path.strip_prefix(dir).map_err(|e| e.to_string())?;
            if stays.iter().any(|s| s == from) || from == Path::new(LIST) {
            } else if stays.iter().any(|s| s.starts_with(from)) {
                folders.push(path);
            } else {
                gone(&path)?;
            }
        }
    }
    write_list(dir, "").map(|()| true)
}

fn text(file: &Path) -> String {
    files::bytes(file).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
}
/// The downloaded page says so in its first lines. A page of the user can have a link to it.
pub fn is_adminer(file: &Path) -> bool {
    let start = text(file).chars().take(2000).collect::<String>();
    ["https", "http"].iter().any(|h| start.contains(&format!("@link {h}://www.adminer.org")))
}
/// May index.php be written? BHServe's login page, Adminer itself (before 2.0.1), or none.
pub fn index_is_ours(index: &Path) -> bool {
    is_there(index) == Ok(false) || is_adminer(index) || text(index).contains("Generated by BHServe")
}
/// Adminer goes. True: something of the user is left, and so is the folder.
pub fn remove_adminer(dir: &Path) -> Result<bool, String> {
    if is_link(dir) {
        return gone(dir).map(|()| false);
    }
    let (index, adminer, mongo) = (dir.join("index.php"), dir.join("adminer.php"), dir.join("mongo.php"));
    // Adminer itself is the last: it says that this folder is ours, also after a removal that was cut off.
    let all = [
        (text(&mongo).contains("add_driver(\"mongo\""), mongo),
        (true, dir.join("bhserve-login.php")),
        (true, dir.join(".DS_Store")),
        (index_is_ours(&index), index),
        (is_adminer(&adminer), adminer),
    ];
    let failed: Vec<String> = all.iter().filter(|(ours, _)| *ours).filter_map(|(_, f)| gone(f).err()).collect();
    if !failed.is_empty() {
        return Err(failed.join("\n"));
    }
    // Only when nothing else is in it.
    let _ = gone(&dir.join(LIST));
    let _ = fs::remove_dir(dir);
    if dir.is_dir() { write_list(dir, "").map(|()| true) } else { Ok(false) }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn folder(name: &str, all: &[(&str, &str)]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("bhserve web {name} {}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        add(&dir, all);
        dir
    }
    fn add(dir: &Path, all: &[(&str, &str)]) {
        for (file, text) in all {
            fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
            fs::write(dir.join(file), text).unwrap();
        }
    }
    fn left(dir: &Path) -> String {
        all_files(dir, &[]).unwrap().replace('\n', " ")
    }
    fn read(file: PathBuf) -> String {
        fs::read_to_string(file).unwrap()
    }

    #[test]
    fn an_update_brings_the_users_files_along() {
        // As BHServe up to 3.0 made it, without a list, and another release.
        let d = folder("update", &[
            ("old/index.php", ""), ("old/libraries/x", "old"), ("old/RELEASE-DATE-5.2.1", ""), ("old/themes/metro/x", ""), ("old/tmp/x", ""), ("old/later", "old"),
            ("old/config.footer.inc.php", "mine"), ("old/project/index.php", "mine"), ("old/themes/dark/x", "mine"),
            ("new/index.php", "new"), ("new/themes/metro/x", "new"), ("new/later", "new"), ("new/js/a.js", "new"), ("new/RELEASE-DATE-5.2.3", ""),
        ]);
        let (old, new) = (d.join("old"), d.join("new"));
        note(&new).unwrap();
        bring_along(&old, &new).unwrap();
        assert_eq!(left(&new), ".bhserve-files RELEASE-DATE-5.2.3 config.footer.inc.php index.php js/a.js later project/index.php themes/dark/x themes/metro/x");
        // Again, and nothing there.
        bring_along(&old, &new).unwrap();
        bring_along(&d.join("nothing"), &new).unwrap();

        // With a list also what lies between phpMyAdmin's own files. The next release has one of these names.
        add(&new, &[("js/mine.js", "mine"), ("js/own/x", "mine"), ("js/b.js", "mine"), ("themes/metro/mine.css", "mine"), ("tmp/cache", "")]);
        let next = d.join("next");
        add(&next, &[("index.php", "next"), ("js/a.js", "next"), ("js/b.js", "next"), ("RELEASE-DATE-5.3.0", "")]);
        note(&next).unwrap();
        bring_along(&new, &next).unwrap();
        assert_eq!(left(&next), ".bhserve-files RELEASE-DATE-5.3.0 config.footer.inc.php index.php js/a.js js/b.js js/mine.js js/old-b.js js/own/x project/index.php themes/dark/x themes/metro/mine.css");
        assert_eq!((read(next.join("js/b.js")), read(next.join("js/old-b.js"))), ("next".into(), "mine".into()));
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_same_release_says_what_an_old_copy_has() {
        let d = folder("same", &[
            ("old/index.php", ""), ("old/js/a.js", ""), ("old/RELEASE-DATE-5.2.3", ""), ("old/js/mine.js", "mine"),
            ("new/index.php", ""), ("new/js/a.js", ""), ("new/RELEASE-DATE-5.2.3", ""),
        ]);
        note(&d.join("new")).unwrap();
        bring_along(&d.join("old"), &d.join("new")).unwrap();
        assert_eq!(left(&d.join("new")), ".bhserve-files RELEASE-DATE-5.2.3 index.php js/a.js js/mine.js");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn an_update_that_was_cut_off_loses_nothing() {
        // The user went on in the new folder before the old one was emptied.
        let d = folder("cut", &[
            ("old/.bhserve-files", "index.php"), ("old/index.php", "old"), ("old/project/first.php", "first"), ("old/project/both.php", "one"), ("old/project/same", "x"),
            ("new/index.php", "new"), ("new/.bhserve-files", "index.php"), ("new/project/second.php", "second"), ("new/project/both.php", "two"), ("new/project/same", "x"),
        ]);
        bring_along(&d.join("old"), &d.join("new")).unwrap();
        let p = d.join("new/project");
        assert_eq!(left(&p), "both.php first.php old-both.php same second.php");
        assert_eq!((read(p.join("both.php")), read(p.join("old-both.php")), read(d.join("new/index.php"))), ("two".into(), "one".into(), "new".into()));
        fs::remove_dir_all(&d).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn what_is_behind_a_link_stays_as_it_is() {
        use std::os::unix::fs::symlink;
        let his = [("his/index.php", ""), ("his/js/x", ""), ("his/themes/metro/x", ""), ("his/themes/dark/x", ""), ("his/adminer.php", "@link https://www.adminer.org/"), ("his/bhserve-login.php", ""), ("new/index.php", "")];
        let d = folder("link", &his);
        let (link, before) = (d.join("old"), left(&d.join("his")));
        symlink(d.join("his"), &link).unwrap();
        bring_along(&link, &d.join("new")).unwrap();
        assert_eq!(left(&d.join("new")), "index.php");
        assert!(!remove_phpmyadmin(&link).unwrap() && !is_link(&link));
        symlink(d.join("his"), &link).unwrap();
        assert!(!remove_adminer(&link).unwrap() && !is_link(&link));
        assert_eq!(left(&d.join("his")), before);
        // The same for one inside: the link goes along, or stays.
        symlink(d.join("his"), d.join("new/project")).unwrap();
        note(&d.join("new")).unwrap();
        fs::write(d.join("new").join(LIST), "index.php").unwrap();
        assert!(remove_phpmyadmin(&d.join("new")).unwrap() && is_link(&d.join("new/project")));
        assert_eq!(left(&d.join("his")), before);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_removal_leaves_the_users_files() {
        let all = [("index.php", ""), ("js/x", ""), ("themes/metro/x", ""), ("newer/x", ""), ("RELEASE-DATE-5.2.3", ""), (".DS_Store", ""), ("config.inc.php", "")];
        let d = folder("remove", &all);
        fs::create_dir_all(d.join("vendor/one/empty")).unwrap();
        note(&d).unwrap();
        assert!(Known::of(&d, None).users(&d).unwrap().is_empty());
        add(&d, &[("mine.txt", ""), ("themes/dark/x", ""), ("themes/metro/mine.css", ""), ("js/own/x", "")]);
        assert!(has_phpmyadmin(&d) && remove_phpmyadmin(&d).unwrap());
        assert_eq!(left(&d), ".bhserve-files js/own/x mine.txt themes/dark/x themes/metro/mine.css");
        // From now on every name is the user's.
        add(&d, &[("index.php", "mine")]);
        assert!(!has_phpmyadmin(&d) && is_phpmyadmins(&d));
        add(&d, &[("tmp/export.sql", "mine"), ("config.inc.php", "mine")]);
        assert!(remove_phpmyadmin(&d).unwrap());
        assert_eq!(left(&d), ".bhserve-files config.inc.php index.php js/own/x mine.txt themes/dark/x themes/metro/mine.css tmp/export.sql");
        fs::remove_dir_all(&d).unwrap();
        // Without a list, and nothing of the user.
        let d = folder("remove", &all[..3]);
        assert!(!remove_phpmyadmin(&d).unwrap() && !d.exists());
        assert!(!remove_phpmyadmin(&d).unwrap(), "nothing there is fine");
        // Capitals make another folder on Linux; everywhere else it is the same one.
        let d = folder("remove", &[("index.php", ""), ("Themes/dark/x", "mine"), ("Themes/metro/x", "")]);
        assert!(remove_phpmyadmin(&d).unwrap() && d.join("Themes/dark/x").is_file());
        assert_eq!(d.join("Themes/metro/x").exists(), cfg!(target_os = "linux"));
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn adminer_and_a_page_of_the_user() {
        let adminer = "<?php\n/** Adminer\n* @link https://www.adminer.org/\n*/";
        let page = "<?php // mine ?><a href=\"https://www.adminer.org/\">Adminer</a>";
        let d = folder("adminer", &[("adminer.php", adminer), ("index.php", page), ("mongo.php", "add_driver(\"mongo\""), ("bhserve-login.php", "")]);
        assert!(!index_is_ours(&d.join("index.php")) && index_is_ours(&d.join("adminer.php")) && index_is_ours(&d.join("none")));
        assert!(remove_adminer(&d).unwrap());
        assert_eq!(left(&d), ".bhserve-files index.php");
        assert!(only_users_files(&d));
        fs::write(d.join("index.php"), include_str!("../../../engine/adminer-login.php")).unwrap();
        assert!(!remove_adminer(&d).unwrap() && !d.exists());
    }
}
