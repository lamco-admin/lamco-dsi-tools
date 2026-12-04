//! The session bus name `org.freedesktop.ScreenSaver`, as far as holding off
//! a desktop's idle handling goes.
//!
//! Which service owns the name differs by desktop, and so does where its
//! object is and what it does with a request. Nothing of that is written
//! here as known: The caller looks up who owns the name, reads the object's
//! own introspection document, and calls `Inhibit` only where that document
//! declares it as taking two strings and answering with a number. Each call
//! and its answer goes into the capture.

use zbus::Connection;

use super::Fault;
use super::dbus;

pub(crate) const BUS_NAME: &str = "org.freedesktop.ScreenSaver";
pub(crate) const INTERFACE: &str = "org.freedesktop.ScreenSaver";

/// The two object paths the interface is looked for at, in this order.
pub(crate) const PATHS: [&str; 2] = ["/org/freedesktop/ScreenSaver", "/ScreenSaver"];

/// Ask the service to hold off the session's idle handling. The number that
/// comes back is what `UnInhibit` takes.
pub(crate) async fn inhibit(
    conn: &Connection,
    path: &str,
    application: &str,
    reason: &str,
) -> Result<u32, Fault> {
    let doing = format!("calling {INTERFACE}.Inhibit at {path}");
    let reply = conn
        .call_method(
            Some(BUS_NAME),
            path,
            Some(INTERFACE),
            "Inhibit",
            &(application, reason),
        )
        .await
        .map_err(|e| dbus::fault_of_zbus(&e, &doing))?;
    reply
        .body()
        .deserialize::<u32>()
        .map_err(|e| Fault::failed(format!("{doing}: Its reply held no cookie: {e}")))
}

/// Give back what [`inhibit`] took.
pub(crate) async fn uninhibit(conn: &Connection, path: &str, cookie: u32) -> Result<(), Fault> {
    let doing = format!("calling {INTERFACE}.UnInhibit at {path}");
    conn.call_method(
        Some(BUS_NAME),
        path,
        Some(INTERFACE),
        "UnInhibit",
        &(cookie,),
    )
    .await
    .map(|_| ())
    .map_err(|e| dbus::fault_of_zbus(&e, &doing))
}
