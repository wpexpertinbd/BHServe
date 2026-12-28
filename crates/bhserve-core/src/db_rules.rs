//! The rules for databases that are the same on every system.

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Engine {
    Mysql,
    Postgres,
    Mongo,
}

pub fn engine(name: &str) -> Result<Engine, String> {
    match name {
        "mysql" | "mariadb" => Ok(Engine::Mysql),
        "pg" | "postgres" | "postgresql" => Ok(Engine::Postgres),
        "mongodb" | "mongo" => Ok(Engine::Mongo),
        _ => Err(format!("unknown engine: {name} (mysql|pg|mongodb)")),
    }
}

/// Letters, digits and _ only, and not a database the server itself needs. Such a name is safe between any quotes.
pub fn valid(engine: Engine, name: &str) -> Result<(), String> {
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return Err(format!("invalid db name '{name}' (use letters, digits, underscore)"));
    }
    if engine == Engine::Postgres && name.len() > 63 {
        // It would cut the rest off, and so take another database for this one.
        return Err("a PostgreSQL name can have at most 63 characters".into());
    }
    let (whose, own): (_, &[&str]) = match engine {
        Engine::Mysql => ("the database server's", &["mysql", "sys", "information_schema", "performance_schema"]),
        Engine::Postgres => ("PostgreSQL's", &["postgres", "template0", "template1"]),
        Engine::Mongo => ("MongoDB's", &["admin", "config", "local"]),
    };
    if own.contains(&name.to_ascii_lowercase().as_str()) {
        return Err(format!("'{name}' is {whose} own database — choose another name"));
    }
    Ok(())
}

/// For between two quotes in MySQL.
pub fn text(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\'', "\\'")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        for (e, name, good) in [
            (Engine::Mysql, "shop_1", true), (Engine::Mysql, "", false), (Engine::Mysql, "a-b", false), (Engine::Mysql, "a`b", false), (Engine::Mysql, "ü", false),
            (Engine::Mysql, "MySQL", false), (Engine::Mysql, "sys", false), (Engine::Mysql, "postgres", true),
            (Engine::Postgres, "template1", false), (Engine::Postgres, "mysql", true), (Engine::Mongo, "Admin", false),
        ] {
            assert_eq!(valid(e, name).is_ok(), good, "{name}");
        }
    }

    #[test]
    fn quotes() {
        assert_eq!(text(r"a'b\'c"), r"a\'b\\\'c");
    }
}
