//! What "remove with files and database" deletes, and removing a site's own files.
//! One plan for what the app shows and what is then done. Only what surely belongs to this site is in it; everything else
//! stays, with the reason. In doubt it stays.

use crate::change::Change;
use crate::files;
use crate::report::Report;
use crate::sites::{exact, names, Sites};
use crate::unix::app_settings;
use std::io::ErrorKind::{NotADirectory, NotFound};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// The database name BHServe gives a site.
pub fn database_name(site: &str) -> String {
    site.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect()
}

/// A folder's true place, links followed. None: there is no such folder. An error: it can't be known.
fn place(folder: &Path) -> Result<Option<PathBuf>, String> {
    match folder.canonicalize() {
        Ok(p) => Ok(Some(p)),
        Err(e) if matches!(e.kind(), NotFound | NotADirectory) => Ok(None),
        Err(e) => Err(format!("{} can't be read: {e}", folder.display())),
    }
}
fn real(folder: &str) -> Option<PathBuf> {
    let p = Path::new(folder);
    if p.is_absolute() { place(p).ok().flatten().filter(|p| p.is_dir()) } else { None }
}
/// What a folder is, whatever it is called: macOS takes "Shop" and "shop" for the same.
fn id(p: &Path) -> Option<(u64, u64)> {
    std::fs::metadata(p).map(|m| (m.dev(), m.ino())).ok()
}
/// Is it this folder, or something inside it?
fn within(inner: &Path, outer: &Path) -> bool {
    let outer = id(outer);
    outer.is_some() && inner.ancestors().any(|p| id(p) == outer)
}

/// The statements of an nginx or Apache file, each as its words.
fn statements(text: &str, apache: bool) -> Vec<Vec<String>> {
    let (mut all, mut words, mut word) = (Vec::new(), Vec::new(), None::<String>);
    let mut chars = text.chars();
    let mut quote = None;
    while let Some(c) = chars.next() {
        if quote == Some(c) {
            quote = None;
        } else if c == '\\' {
            word.get_or_insert_default().extend(chars.next());
        } else if quote.is_some() {
            word.get_or_insert_default().push(c);
        } else if matches!(c, '"' | '\'') {
            quote = Some(c);
            word.get_or_insert_default();
        } else {
            // A comment goes to the end of its line, but "a#b" is a word.
            let end = c == '#' && word.is_none() && chars.by_ref().any(|c| c == '\n') || c == '\n';
            if !end && !c.is_whitespace() && (apache || !matches!(c, ';' | '{' | '}')) {
                word.get_or_insert_default().push(c);
                continue;
            }
            words.extend(word.take());
            if if apache { end } else { matches!(c, ';' | '{' | '}') } {
                all.push(std::mem::take(&mut words));
            }
        }
    }
    words.extend(word);
    all.push(words);
    all
}

/// The folders a site file names, and the files it takes in. A file of the user may be written in any way nginx allows.
fn folders_in(text: &str, apache: bool) -> (Vec<String>, Vec<String>) {
    let (mut folders, mut files) = (Vec::new(), Vec::new());
    for s in statements(text, apache) {
        let Some((first, rest)) = s.split_first() else { continue };
        // With a variable: any folder below the part before it.
        let folder = |f: String| match f.split_once('$') {
            Some((start, _)) => start.rsplit_once('/').map_or("/".into(), |(dir, _)| format!("{dir}/")),
            None => f,
        };
        match (first.to_ascii_lowercase().as_str(), apache) {
            // Old site files have folders with spaces and without quotes.
            ("root" | "alias", false) | ("documentroot", true) => folders.push(folder(rest.join(" "))),
            ("alias", true) => folders.extend(rest.last().cloned().map(folder)),
            ("include", false) | ("include" | "includeoptional", true) => files.extend(rest.first().cloned()),
            _ => {}
        }
    }
    (folders, files)
}

/// The folders of a site file and of what it takes in.
fn folders_of(file: &Path, base: &Path, apache: bool, deep: u8, found: &mut Vec<PathBuf>) -> Result<(), String> {
    let (folders, taken_in) = folders_in(&exact(file)?, apache);
    found.extend(folders.iter().filter(|f| !f.is_empty()).map(|f| base.join(f)));
    for f in taken_in.iter().filter(|_| deep > 0).map(|f| base.join(f)) {
        let several = f.to_string_lossy().contains(['*', '?', '[']);
        let Some(dir) = f.parent().filter(|_| several) else {
            if f.is_file() {
                folders_of(&f, base, apache, deep - 1, found)?;
            }
            continue;
        };
        let pattern = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
        for f in list(dir)?.iter().filter(|f| f.is_file() && matches(&pattern, &f.file_name().unwrap_or_default().to_string_lossy())) {
            folders_of(f, base, apache, deep - 1, found)?;
        }
    }
    Ok(())
}

/// `*.conf`. One with [a-z] in it may mean any name.
fn matches(pattern: &str, name: &str) -> bool {
    match (pattern.chars().next(), name.chars().next()) {
        _ if pattern.contains('[') => true,
        (None, n) => n.is_none(),
        (Some('*'), n) => matches(pattern.get(1..).unwrap_or_default(), name) || n.is_some_and(|n| matches(pattern, name.get(n.len_utf8()..).unwrap_or_default())),
        (Some(p), Some(n)) if p == '?' || p == n => matches(pattern.get(p.len_utf8()..).unwrap_or_default(), name.get(n.len_utf8()..).unwrap_or_default()),
        _ => false,
    }
}

/// What is in a folder; nothing if it isn't there.
fn list(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let read = std::fs::read_dir(dir).and_then(|l| l.map(|f| f.map(|f| f.path())).collect());
    match read {
        Err(e) if e.kind() == NotFound => Ok(Vec::new()),
        read => read.map_err(|e| format!("{} can't be read: {e}", dir.display())),
    }
}

/// Do the settings of an app in this folder (WordPress, Laravel) name the database?
fn uses_database(folder: &Path, database: &str) -> bool {
    // WordPress also looks for its settings one folder up.
    ["wp-config.php", "../wp-config.php", ".env", "../.env"].iter().map(|f| folder.join(f)).any(|f| match std::fs::metadata(&f) {
        // It can't be read: then it may.
        Ok(m) => m.is_file() && files::text(&f).is_none_or(|text| names_database(&text, database)),
        Err(e) => !matches!(e.kind(), NotFound | NotADirectory),
    })
}
/// `define( 'DB_NAME', 'shop' )`, `DB_DATABASE=shop`. MariaDB on a Mac takes "Shop" and "shop" for the same.
fn names_database(text: &str, database: &str) -> bool {
    let unquoted = |s: &'_ str| -> usize { usize::from(s.starts_with(['\'', '"'])) };
    ["DB_NAME", "DB_DATABASE"].iter().any(|key| {
        text.split(key).skip(1).any(|rest| {
            let rest = rest.get(unquoted(rest)..).unwrap_or_default();
            let value = match rest.trim_start().strip_prefix(',') {
                Some(value) => value.trim_start(),
                None => match rest.trim_start_matches([' ', '\t']).strip_prefix('=') {
                    Some(value) => value.trim_start_matches([' ', '\t']),
                    None => return false,
                },
            };
            let value = value.get(unquoted(value)..).unwrap_or_default();
            let (start, end) = (value.get(..database.len()), value.get(database.len()..).unwrap_or_default());
            start.is_some_and(|s| s.eq_ignore_ascii_case(database)) && (end.is_empty() || end.starts_with(['\'', '"', ' ', '\t', '\r', '\n']))
        })
    })
}

/// Empty `path` or `database`: it is not deleted, and `*_why` says why.
#[derive(Default, Debug)]
pub struct Plan {
    pub path: String,
    /// Which folder that is, should another one get its name.
    pub path_id: String,
    pub path_why: String,
    /// The folder is a whole project (Laravel), not just what is served.
    pub project: bool,
    pub database: String,
    pub database_why: String,
}

impl Sites<'_> {
    fn record(&self, name: &str, kind: &str) -> PathBuf {
        self.home.join("sites-meta").join(format!("{name}.{kind}"))
    }
    fn recorded(&self, name: &str, kind: &str) -> String {
        files::text(self.record(name, kind)).and_then(|t| t.lines().next().map(str::to_string)).unwrap_or_default()
    }

    /// The folders of every other site: web root, project, Node or Python app. An error if one can't be known.
    fn other_folders(&self, name: &str) -> Result<Vec<PathBuf>, String> {
        let mut found = Vec::new();
        for (server, apache) in [("nginx", false), ("apache", true)] {
            let base = self.home.join(server);
            for file in list(&base.join("sites"))? {
                let site = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
                let site = site.strip_suffix(".conf.disabled").or_else(|| site.strip_suffix(".conf"));
                if site.is_some_and(|s| s != name && !s.starts_with('.')) {
                    folders_of(&file, &base, apache, 3, &mut found)?;
                }
            }
        }
        for other in names(self.home)?.iter().filter(|n| *n != name) {
            found.push(self.recorded(other, "root").into());
        }
        for dir in ["node-sites", "py-sites"] {
            for file in list(&self.home.join(dir))? {
                if file.extension().is_none_or(|e| e != "json") || file.file_stem().is_some_and(|n| n == name) {
                    continue;
                }
                let get = app_settings(exact(&file)?);
                for folder in ["fe_dir", "be_dir", "dir"].map(get) {
                    // From where it was added: no longer known.
                    if !folder.is_empty() && !folder.starts_with('/') {
                        return Err(format!("{} has a folder that does not start with /: {folder}", file.display()));
                    }
                    found.push(folder.into());
                }
            }
        }
        let mut all = Vec::new();
        for folder in found.into_iter().filter(|f| !f.as_os_str().is_empty()) {
            if let Some(real) = place(&folder)? {
                // As it is named too: what it leads through (a link in another project) is needed as well.
                all.extend([folder, real]);
            }
        }
        Ok(all)
    }

    pub fn plan(&self, name: &str, user_home: &str) -> Result<Plan, String> {
        let site = self.load(name)?.site;
        let mut plan = Plan::default();
        let mut root = site.root;
        // Laravel is served from <project>/public: the project is meant, if the site still points there.
        let project = self.recorded(name, "root");
        if !project.is_empty() && root == format!("{project}/public") {
            root = project;
            plan.project = true;
        }
        let others = self.other_folders(name);
        match self.may_go(&root, user_home, others.as_deref()) {
            Ok(path) => {
                plan.path_id = id(Path::new(&path)).map(|(d, i)| format!("{d}:{i}")).unwrap_or_default();
                plan.path = path;
            }
            Err(why) => plan.path_why = why,
        }
        match self.database_may_go(name, others.as_deref()) {
            Ok(database) => plan.database = database,
            Err(why) => plan.database_why = why,
        }
        Ok(plan)
    }

    /// The folder's true place, or why it stays.
    fn may_go(&self, root: &str, user_home: &str, others: Result<&[PathBuf], &String>) -> Result<String, String> {
        if root.is_empty() {
            return Err("This site has no folder of its own.".into());
        }
        let folder = real(root).ok_or_else(|| format!("The folder {root} does not exist."))?;
        let shown = folder.display();
        let home = real(user_home).filter(|h| within(&folder, h) && !within(h, &folder));
        if home.is_none() {
            return Err(format!("{shown} is not inside your home folder. Delete it yourself if you no longer need it."));
        }
        let all_sites = real(&self.folder);
        let others = others.map_err(|e| format!("Another site may use {shown}: {e}."))?;
        // The same folder, one inside it, or one around it (a site serving the whole sites folder uses none of them).
        let around = |o: &Path| within(&folder, o) && !all_sites.as_deref().is_some_and(|s| within(s, o) && within(o, s));
        if others.iter().any(|o| within(o, &folder) || around(o)) {
            return Err(format!("{shown} is also used by another site."));
        }
        if all_sites.into_iter().chain(real(&self.home.to_string_lossy())).any(|d| within(&d, &folder)) {
            return Err(format!("{shown} holds more than this site."));
        }
        // Only web tools and sites are in there as folders of their own; the rest is what BHServe works with.
        let apps = self.home.join("apps");
        let own = |d: &Path| within(&folder, d) && !within(d, &folder);
        if within(&folder, self.home) && !own(&apps) && !own(Path::new(&self.folder)) {
            return Err(format!("{shown} belongs to BHServe itself."));
        }
        match folder.to_str() {
            Some(s) if !s.contains(char::is_control) => Ok(s.into()),
            _ => Err(format!("{shown} has a name BHServe can't handle. Delete it yourself if you no longer need it.")),
        }
    }

    fn database_may_go(&self, name: &str, others: Result<&[PathBuf], &String>) -> Result<String, String> {
        let database = self.recorded(name, "db");
        if database.is_empty() || database != database_name(name) {
            return Err("BHServe has no record of creating a database for this site. If it has one, delete it under Databases.".into());
        }
        let others = others.map_err(|e| format!("Another site may use this database: {e}."))?;
        if let Some(folder) = others.iter().rev().find(|f| uses_database(f, &database)) {
            return Err(format!("The site in {} uses this database too.", folder.display()));
        }
        // demo.one and demo-one both use demo_one
        match names(self.home)?.iter().rev().find(|n| *n != name && database_name(n) == database) {
            Some(other) => Err(format!("The site {other} uses the same database name ({database}).")),
            None => Ok(database),
        }
    }

    /// Delete the site's folder, if the plan made now still says exactly this one.
    pub fn delete_folder(&self, name: &str, user_home: &str, confirmed: &str, confirmed_id: &str, report: &mut Report) -> Result<(), String> {
        let plan = self.plan(name, user_home)?;
        if confirmed.is_empty() || plan.path != confirmed || plan.path_id != confirmed_id {
            return Err(format!("the files were not deleted: {confirmed} is no longer only this site's folder. {}", plan.path_why).trim_end().into());
        }
        std::fs::remove_dir_all(confirmed).map_err(|e| format!("could not delete all of {confirmed} ({e}) — the site is still there, so you can try again"))?;
        report.ok(format!("deleted files: {confirmed}"));
        Ok(())
    }

    /// The site's own files in BHServe's folder: afterwards it is gone.
    pub fn forget(&self, name: &str, change: &mut Change) -> Result<(), String> {
        let nginx = self.home.join("nginx/sites");
        let app = |dir: &str| self.home.join(dir).join(format!("{name}.json"));
        for file in [
            nginx.join(format!("{name}.conf")),
            nginx.join(format!("{name}.conf.disabled")),
            self.apache_file(name),
            app("node-sites"),
            app("py-sites"),
            self.record(name, "root"),
            self.record(name, "db"),
        ] {
            change.remove(&file).map_err(|e| format!("could not delete {}: {e}", file.display()))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_that_name_the_database() {
        for yes in ["define( 'DB_NAME', 'shop' );", "define(\"DB_NAME\",\"shop\");", "DB_DATABASE=shop", "DB_DATABASE = \"shop\"", "DB_DATABASE='shop' # x", "DB_DATABASE=shop\r", "X=DB_NAME DB_NAME=shop", "define(\n  'DB_NAME',\n  'shop'\n);", "DB_DATABASE=Shop\nX=1"] {
            assert!(names_database(yes, "shop"), "{yes}");
        }
        for no in ["DB_DATABASE=shop2", "DB_DATABASE=myshop", "DB_USER=shop", "define('DB_NAME', 'x'); // shop", "DB_NAME shop", "", "DB_NAME", "DB_DATABASE=\nshop=1", "DB_NAME=ü"] {
            assert!(!names_database(no, "shop"), "{no}");
        }
    }

    #[test]
    fn folders_of_a_file() {
        let nginx = |t: &str| folders_in(t, false);
        assert_eq!(nginx("server {\n  root \"/a b/c\"; # root /x;\n root /d;\n\troot\t/e ;\n rooted /f;\n}").0, ["/a b/c", "/d", "/e"]);
        assert_eq!(nginx("server { listen 80; root '/o ne'; location /x { alias /t\\ wo/; } }").0, ["/o ne", "/t wo/"]);
        assert_eq!(nginx("root\n  /next/line;\nroot /old one/x;\nroot /v/w$host/x; root $all; root /a#b;").0, ["/next/line", "/old one/x", "/v/", "/", "/a#b"]);
        assert_eq!(nginx("include a.conf; include \"/b/*.conf\";").1, ["a.conf", "/b/*.conf"]);
        let apache = "<VirtualHost *:8080>\n  DocumentRoot \"/g h\"\n# DocumentRoot /no\nDOCUMENTROOT /i\n Alias /x '/j k'\nIncludeOptional more/*.conf\n</VirtualHost>";
        assert_eq!(folders_in(apache, true), (vec!["/g h".into(), "/i".into(), "/j k".into()], vec!["more/*.conf".into()]));
        for (pattern, name, yes) in [("*.conf", "a.conf", true), ("*.conf", "a.conf.bak", false), ("a?c*", "aüc", true), ("*", "", true), ("a", "ab", false), ("[ab].x", "b.x", true)] {
            assert_eq!(matches(pattern, name), yes, "{pattern} {name}");
        }
        assert_eq!(database_name("a.b-c_1"), "a_b_c_1");
    }
}
