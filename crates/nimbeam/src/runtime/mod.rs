mod appearance;
pub use appearance::*;
mod awake;
pub use awake::*;
mod computer;
mod download;
use download::download;
mod release;
pub use computer::*;
pub use release::*;
mod config;
pub use config::*;
mod desktop;
pub use desktop::*;
mod keys;
pub use keys::*;
mod language;
pub use language::*;
mod keychain;
pub use keychain::*;
mod attachments;
pub use attachments::*;
mod pictures;
pub use pictures::*;
mod media;
pub use media::*;
mod speech;
pub use speech::*;
mod phones;
#[cfg(test)]
mod phones_tests;
pub use phones::*;
mod remotes;
#[cfg(test)]
mod remotes_tests;
pub use remotes::*;
mod app_tool;
mod services;
pub use services::*;
mod watch;
pub use watch::*;

use std::sync::{
    Arc,
    mpsc::{self, Receiver, TryRecvError},
};
pub type Notify = Arc<dyn Fn() + Send + Sync>;
pub struct Worker<T>(Receiver<T>);
impl<T: Send + 'static> Worker<T> {
    pub fn start(
        notify: &Notify,
        task: impl FnOnce() -> T + Send + 'static,
    ) -> std::io::Result<Self> {
        let notify = notify.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new().spawn(move || {
            let result = task();
            if tx.send(result).is_ok() {
                notify()
            }
        })?;
        Ok(Self(rx))
    }
    pub fn result(&self) -> Result<T, TryRecvError> {
        self.0.try_recv()
    }
    pub fn finish(self) -> Option<T> {
        self.0.recv().ok()
    }
}
