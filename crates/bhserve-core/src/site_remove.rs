//! What "remove with files and database" deletes, and removing a site's own files.
//! One plan for what the app shows and what is then done. Only what surely belongs to this site is in it; everything else
//! stays, with the reason. In doubt it stays.

use crate::change::Change;
use crate::files;
use crate::report::Report;
use crate::sites::{names, Sites};
use crate::unix::app_settings;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// The database name BHServe gives a site.
pub fn database_name(site: &str) -> String {
    site.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect()
}

/// A folder's true place, links followed.
fn real(folder: &str) -> Option<PathBuf> {
    let p = Path::new(folder);
    if !p.is_absolute() || !p.is_dir() {
        return None;
    }
    p.canonicalize().ok()
}
/// Is it this folder, or something inside it? Compared by what they are: macOS takes "Shop" and "shop" for the same.
fn within(inner: &Path, outer: &Path) -> bool {
    let id = |p: &Path| std::fs::metadata(p).map(|m| (m.dev(), m.ino())).ok();
    let outer = id(outer);
    outer.is_some() && inner.ancestors().any(|p| id(p) == outer)
}

/// Every folder a site's nginx or Apache file names (a file of the user may have several).
fn folders_in(text: &str) -> Vec<String> {
    let value = |l: &str, word: &str| -> Option<String> {
        let rest = l.trim_start().strip_prefix(word).filter(|r| r.starts_with([' ', '\t']))?.trim();
        Some(match rest.strip_prefix('"') {
            Some(quoted) => quoted.split('"').next()?.into(),
            None => rest.split(';').next()?.trim().into(),
        })
    };
    text.lines().filter_map(|l| value(l, "root").or_else(|| value(l, "DocumentRoot"))).collect()
}

/// Do the settings of an app in this folder (WordPress, Laravel) name the database?
fn uses_database(folder: &Path, database: &str) -> bool {
    ["wp-config.php", ".env", "../.env"].iter().map(|f| folder.join(f)).filter(|f| f.is_file()).any(|f| {
        // It can't be read: then it may.
        files::text(&f).is_none_or(|text| text.lines().any(|l| line_names(l, database)))
    })
}
/// `define( 'DB_NAME', 'shop' )`, `DB_DATABASE=shop`
fn line_names(line: &str, database: &str) -> bool {
    let quote = |s: &'_ str| -> usize { usize::from(s.starts_with(['\'', '"'])) };
    ["DB_NAME", "DB_DATABASE"].iter().any(|key| {
        line.split(key).skip(1).any(|rest| {
            let rest = rest.get(quote(rest)..).unwrap_or_default().trim_start();
            let Some(value) = rest.strip_prefix(['=', ',']).map(str::trim_start) else { return false };
            let value = value.get(quote(value)..).unwrap_or_default();
            value.strip_prefix(database).is_some_and(|end| end.is_empty() || end.starts_with(['\'', '"', ' ', '\t', '\r']))
        })
    })
}

/// Empty `path` or `database`: it is not deleted, and `*_why` says why.
#[derive(Default, Debug)]
pub struct Plan {
    pub path: String,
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
        for other in names(self.home)?.iter().filter(|n| *n != name) {
            let nginx = self.home.join("nginx/sites");
            for file in [nginx.join(format!("{other}.conf")), nginx.join(format!("{other}.conf.disabled")), self.apache_file(other)] {
                if file.exists() {
                    found.extend(folders_in(&files::text(&file).ok_or_else(|| format!("{} can't be read", file.display()))?));
                }
            }
            found.push(self.recorded(other, "root"));
        }
        for dir in ["node-sites", "py-sites"] {
            let list = match std::fs::read_dir(self.home.join(dir)) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                list => list.map_err(|e| format!("{dir} can't be read: {e}"))?,
            };
            for file in list {
                let file = file.map_err(|e| format!("{dir} can't be read: {e}"))?.path();
                if file.extension().is_none_or(|e| e != "json") || file.file_stem().is_some_and(|n| n == name) {
                    continue;
                }
                let get = app_settings(files::text(&file).ok_or_else(|| format!("{} can't be read", file.display()))?);
                found.extend(["fe_dir", "be_dir", "dir"].map(get));
            }
        }
        Ok(found.iter().filter_map(|f| real(f)).collect())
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
            Ok(path) => plan.path = path,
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
    pub fn delete_folder(&self, name: &str, user_home: &str, confirmed: &str, report: &mut Report) -> Result<(), String> {
        let plan = self.plan(name, user_home)?;
        if confirmed.is_empty() || plan.path != confirmed {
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
        for yes in ["define( 'DB_NAME', 'shop' );", "define(\"DB_NAME\",\"shop\");", "DB_DATABASE=shop", "DB_DATABASE = \"shop\"", "DB_DATABASE='shop' # x", "DB_DATABASE=shop\r", "X=DB_NAME DB_NAME=shop"] {
            assert!(line_names(yes, "shop"), "{yes}");
        }
        for no in ["DB_DATABASE=shop2", "DB_DATABASE=myshop", "DB_USER=shop", "define('DB_NAME', 'x'); // shop", "DB_NAME shop", "", "DB_NAME"] {
            assert!(!line_names(no, "shop"), "{no}");
        }
    }

    #[test]
    fn folders_of_a_file() {
        assert_eq!(folders_in("server {\n  root \"/a b/c\"; # x\n root /d;\n\troot\t/e ;\n rooted /f;\n DocumentRoot \"/g\"\n}"), ["/a b/c", "/d", "/e", "/g"]);
        assert_eq!(database_name("a.b-c_1"), "a_b_c_1");
    }
}
