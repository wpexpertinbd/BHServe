//! What "remove with files and database" deletes on Windows. One plan for what the app shows and what is then done.
//! Only what surely belongs to this site is in it; everything else stays, with the reason. In doubt it stays.
//! No Windows calls here, so it is tested on every system.

use crate::site::{database_name, names_database};
use crate::win_rules::is_under;
use crate::files;
use std::io::ErrorKind::{NotADirectory, NotFound};
use std::path::{Path, PathBuf};

const NO_RECORD: &str = "BHServe has no record of creating a database for this site. If it has one, delete it under Databases.";

/// What BHServe itself made for a site (`sites-meta\NAME.json`). A site from before 2.0.3 has none.
#[derive(Default, Clone)]
pub struct Record {
    pub project: String,
    /// What was served then (Laravel: project\public).
    pub served: String,
    /// "" = none, or it was there before; and the server it is in.
    pub database: String,
    #[cfg_attr(not(windows), allow(dead_code))]
    pub engine: String,
}

/// Everything the plan depends on.
#[derive(Default)]
pub struct Known {
    pub name: String,
    /// The folder in the site's nginx file, "" = unknown.
    pub root: String,
    pub record: Option<Record>,
    /// "Node" or "Python": the project is the user's own.
    pub app: &'static str,
    /// What other sites and apps use.
    pub other_folders: Vec<String>,
    pub other_sites: Vec<String>,
    /// The user's folder, the sites folder.
    pub allowed_in: Vec<PathBuf>,
    /// Never these, nor a folder that holds one.
    pub protected: Vec<PathBuf>,
    /// BHServe's own folder: databases, programs, settings. Of what is in it, only the sites folder has sites.
    pub ours: PathBuf,
    pub sites_root: PathBuf,
    /// None: the server doesn't tell.
    pub databases: Option<Vec<String>>,
}

/// Empty `path` or `database`: it is not deleted, and `*_why` says why.
#[derive(Default, Debug, PartialEq)]
pub struct Plan {
    pub path: String,
    pub path_why: String,
    /// The folder is a whole project (Laravel), not just what is served.
    pub project: bool,
    pub database: String,
    pub database_why: String,
}

fn text(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}
fn full(p: &Path) -> PathBuf {
    let p = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    // Without the \ at the end; "C:\" keeps its own.
    p.components().collect()
}
/// Where a folder really is, every link on the way followed. What does not exist (yet) stays as it is named.
fn real(p: &Path) -> PathBuf {
    let p = full(p);
    if let Ok(real) = p.canonicalize() {
        let t = text(&real);
        return match t.strip_prefix(r"\\?\UNC\") {
            Some(share) => format!(r"\\{share}").into(),
            None => t.strip_prefix(r"\\?\").map_or(real, PathBuf::from),
        };
    }
    match (p.parent(), p.file_name()) {
        (Some(dir), Some(name)) => real(dir).join(name),
        _ => p,
    }
}
fn same(a: &Path, b: &Path) -> bool {
    text(a).to_lowercase() == text(b).to_lowercase()
}
#[cfg(windows)]
pub fn same_folder(a: &str, b: &str) -> bool {
    !a.is_empty() && same(&full(Path::new(a)), &full(Path::new(b)))
}
fn inside(inner: &Path, outer: &Path) -> bool {
    is_under(&text(inner), &text(outer))
}
/// It is that folder or a parent of it.
fn holds(dir: &Path, other: &Path) -> bool {
    same(dir, other) || inside(other, dir)
}

/// Do the settings of the app in this folder (WordPress, Laravel) name the database?
fn uses_database(folder: &Path, database: &str) -> bool {
    // WordPress also looks for its settings one folder up.
    [folder.join("wp-config.php"), folder.join(".env"), folder.join("..").join("wp-config.php"), folder.join("..").join(".env")].iter().any(|f| {
        match std::fs::metadata(f) {
            // It can't be read: then it may.
            Ok(m) => m.is_file() && files::text(f).is_none_or(|t| names_database(&t, database)),
            Err(e) => !matches!(e.kind(), NotFound | NotADirectory),
        }
    })
}

impl Known {
    pub fn plan(&self) -> Plan {
        let mut plan = Plan::default();
        match self.folder(&mut plan.project) {
            Ok(dir) => plan.path = text(&dir),
            Err(why) => plan.path_why = why,
        }
        match self.database() {
            Ok(name) => plan.database = name,
            Err(why) => plan.database_why = why,
        }
        plan
    }

    fn folder(&self, project: &mut bool) -> Result<PathBuf, String> {
        if !self.app.is_empty() {
            return Err(format!("This is a {} app. BHServe never deletes its project folder.", self.app));
        }
        if self.root.is_empty() {
            return Err("BHServe does not know this site's folder, so no files are deleted.".into());
        }
        // nginx would look for another folder than we do.
        if !Path::new(&self.root).is_absolute() {
            return Err(format!("The site's file does not name a full folder ({}), so no files are deleted.", self.root));
        }
        let mut dir = full(Path::new(&self.root));
        // Laravel is served from <project>\public: the project is meant, if the site still points there.
        if let Some(r) = self.record.as_ref().filter(|r| !r.project.is_empty() && !r.served.is_empty()) {
            let whole = full(Path::new(&r.project));
            if same(&full(Path::new(&r.served)), &dir) && inside(&dir, &whole) {
                (dir, *project) = (whole, true);
            }
        }
        let shown = text(&dir);
        if !dir.is_dir() {
            return Err(format!("The folder {shown} does not exist."));
        }
        // A folder can also be reached through a link: compare where the folders really are.
        let dir = real(&dir);
        let there = |all: &[PathBuf]| all.iter().filter(|p| !p.as_os_str().is_empty()).map(|p| real(p)).collect::<Vec<_>>();
        if !there(&self.allowed_in).iter().any(|a| inside(&dir, a)) {
            return Err(format!("{shown} is not inside your user folder or the sites folder. Delete it yourself if you no longer need it."));
        }
        let known = |p: &Path| Some(p).filter(|p| !p.as_os_str().is_empty()).map(real);
        if let Some(ours) = known(&self.ours).filter(|o| inside(&dir, o) && !same(&dir, o)) {
            if !known(&self.sites_root).is_some_and(|s| inside(&s, &ours) && inside(&dir, &s)) {
                return Err(format!("{shown} belongs to BHServe itself."));
            }
        }
        let shared = there(&self.protected);
        if shared.iter().any(|p| holds(&dir, p)) {
            return Err(format!("{shown} holds more than this site."));
        }
        // The same folder, one inside it, or one around it (a site serving the whole sites folder uses none of them).
        // As it is named too: what it leads through (a link in this project) is needed as well.
        let taken = self.other_folders.iter().filter(|o| !o.is_empty()).any(|o| {
            let (named, o) = (full(Path::new(o)), real(Path::new(o)));
            holds(&dir, &named) || holds(&dir, &o) || (inside(&dir, &o) && !shared.iter().any(|p| same(p, &o)))
        });
        if taken {
            return Err(format!("{shown} is also used by another site."));
        }
        Ok(dir) // where it really is: a link that points elsewhere by the time of the answer is noticed
    }

    fn database(&self) -> Result<String, String> {
        let name = self.record.as_ref().map(|r| r.database.clone()).filter(|d| !d.is_empty() && *d == database_name(&self.name)).ok_or(NO_RECORD)?;
        if let Some(other) = self.other_sites.iter().find(|s| database_name(s).eq_ignore_ascii_case(&name)) {
            return Err(format!("The site {other} uses the same database name ({name})."));
        }
        if let Some(user) = self.other_folders.iter().find(|o| !o.is_empty() && uses_database(Path::new(o), &name)) {
            return Err(format!("The site in {user} uses this database too."));
        }
        if self.databases.as_ref().is_some_and(|all| !all.iter().any(|d| d.eq_ignore_ascii_case(&name))) {
            return Err(format!("The database {name} does not exist any more."));
        }
        Ok(name)
    }
}

impl Plan {
    /// Is it still what the user agreed to? `path` and `database` are what he was shown, "" = nothing; None = not asked.
    pub fn agreed(&self, path: Option<&str>, database: Option<&str>) -> bool {
        let path_ok = path.is_none_or(|p| match (p.is_empty(), self.path.is_empty()) {
            (false, false) => same(&full(Path::new(p)), Path::new(&self.path)),
            (a, b) => a == b,
        });
        path_ok && database.is_none_or(|d| d == self.database)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn only_what_surely_belongs_to_the_site() {
        let d = std::env::temp_dir().join(format!("bhserve-plan-{}", std::process::id()));
        for f in ["www/shop/public", "www/shop2", "www/api/v1", "elsewhere/x", "home"] {
            std::fs::create_dir_all(d.join(f)).unwrap();
        }
        let d = real(&d);
        let at = |p: &str| text(&p.split('/').fold(d.clone(), |d, part| d.join(part)));
        let known = |root: &str, others: &[&str]| Known {
            name: "shop".into(),
            root: at(root),
            other_folders: others.iter().map(|o| at(o)).collect(),
            allowed_in: vec![d.join("www")],
            protected: vec![d.join("www"), d.join("home")],
            ..Known::default()
        };
        assert_eq!(known("www/shop", &["www/shop2"]).plan().path, at("www/shop"));
        assert_eq!(known("www/shop", &["www"]).plan().path, at("www/shop"));
        for (root, others) in [
            ("www/shop", &["www/shop"][..]),
            ("www/shop", &["www/SHOP/public"]),
            ("www/api/v1", &["www/api"]),
            ("www", &[]),
            ("www/none", &[]),
            ("elsewhere/x", &[]),
            ("www/shop/..", &[]),
        ] {
            let p = known(root, others).plan();
            assert!(p.path.is_empty() && !p.path_why.is_empty(), "{root} {others:?}: {p:?}");
        }
        // BHServe's own folder: its databases are not a site, wherever a site looks.
        let ours = |root: &str, sites: &str| Known { allowed_in: vec![d.clone()], ours: d.join("home"), sites_root: d.join(sites), ..known(root, &[]) }.plan();
        std::fs::create_dir_all(d.join("home/pgdata")).unwrap();
        std::fs::create_dir_all(d.join("home/www/shop")).unwrap();
        assert!(ours("home/pgdata", "www").path_why.contains("BHServe itself") && ours("home/www/shop", "www").path.is_empty());
        assert_eq!((ours("home/www/shop", "home/www").path, ours("www/shop", "www").path), (at("home/www/shop"), at("www/shop")));
        assert!(ours("home/pgdata", "home/www").path.is_empty() && ours("home/pgdata", "").path.is_empty());
        let relative = Known { root: "www/shop".into(), ..known("www/shop", &[]) }.plan();
        assert!(relative.path.is_empty() && !relative.path_why.is_empty());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(d.join("elsewhere/x"), d.join("www/link")).unwrap();
            assert!(known("www/link", &[]).plan().path.is_empty());
            std::os::unix::fs::symlink(d.join("www/shop2"), d.join("www/other")).unwrap();
            assert!(known("www/shop2", &["www/other"]).plan().path.is_empty());
        }

        // Laravel: the project, as long as the site still serves its public folder.
        let mut k = known("www/shop/public", &[]);
        k.record = Some(Record { project: at("www/shop"), served: at("www/shop/public"), database: "shop".into(), engine: "mariadb".into() });
        let p = k.plan();
        assert_eq!((p.path.as_str(), p.project, p.database.as_str()), (at("www/shop").as_str(), true, "shop"));
        assert!(p.agreed(Some(&at("www/shop")), Some("shop")) && p.agreed(None, None));
        assert!(!p.agreed(Some(""), None) && !p.agreed(Some(&at("www/shop2")), None) && !p.agreed(None, Some("")));
        k.app = "Node";
        assert!(k.plan().path.is_empty());

        // The database: not when somebody else could need it.
        k.databases = Some(vec!["other".into()]);
        assert!(k.plan().database.is_empty());
        k.databases = Some(vec!["Shop".into()]);
        assert_eq!(k.plan().database, "shop");
        k.other_folders = vec![at("www/shop2")];
        std::fs::write(d.join("www/shop2/.env"), "DB_DATABASE=shop\n").unwrap();
        assert!(k.plan().database.is_empty());
        k.other_folders.clear();
        k.other_sites = vec!["SHOP".into()];
        assert!(k.plan().database.is_empty());
        k.other_sites.clear();
        k.name = "shop-2".into();
        assert_eq!(k.plan().database_why, NO_RECORD);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
