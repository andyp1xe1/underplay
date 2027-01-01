use std::sync::mpsc::Sender;

use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use crate::screen::{Ready, Screen, ScreenOptions};
use crate::{Error, GpuPicture, Result};

pub(crate) async fn run(
    _: Screen,
    _: ScreenOptions,
    _: &CancellationToken,
    _: UnboundedReceiver<()>,
    _: watch::Receiver<bool>,
    _: Sender<GpuPicture>,
    _: &Ready,
) -> Result<()> {
    Err(Error::Unavailable("not implemented on this system".into()))
}
