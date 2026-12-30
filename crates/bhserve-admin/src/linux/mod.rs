//! The tasks on Linux (Ubuntu and Debian).

mod boot;
mod download;
mod names;
mod ols;
mod packages;
mod ports;
mod services;
mod trust;
mod update;

pub use crate::system::{no, Done, Failed};
use crate::system::Who;
use bhserve_admin::tasks::{Package, Task};

/// Files that programs of the user load, but only root can change.
const LIBRARY: &str = "/usr/local/lib/bhserve";

pub fn one(who: &Who, task: &Task) -> Done {
    match task {
        Task::Names(names) => names::set(names),
        Task::DnsOn(tld) => names::wildcard(tld),
        Task::DnsOff => names::no_wildcard(),
        Task::PortsOn(_) => ports::on(who),
        Task::PortsOff => ports::off(who),
        Task::BootOn => boot::on(who),
        Task::BootOff => boot::off(),
        Task::Trust(_) => trust::add(who),
        Task::Package(Package::Install, key) => packages::install(who, key),
        Task::Package(Package::Update, key) => packages::update(who, key),
        Task::Package(Package::Remove, key) => packages::remove(key),
        Task::Service(action, key) => services::control(action, key),
        Task::Ioncube(versions) => packages::ioncube(versions),
        Task::WebStart => ports::web_start(who),
        Task::OlsSites(sites) => ols::sites(who, sites),
        Task::Update { name, signature } => update::run(name, signature),
        Task::NamesChange { .. } | Task::Runtime => no("not a task of this system"),
    }
}
