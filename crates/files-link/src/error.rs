//! Why a Link session can't go on (DESIGN 7.9, 10).

/// What ended or refused a Link session.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LinkError {
    /// A frame failed Noise's check: altered, replayed or out of order on its way, so the
    /// session ended rather than trust it (DESIGN 10, "Link relay").
    #[error("A Link frame was altered on its way, so the session ended.")]
    Tampered,
    /// The other PC, or the connection, is gone.
    #[error("The Link session is closed.")]
    Closed,
    /// The other side broke the Link protocol.
    #[error("The other PC broke the Link protocol: {0}")]
    Protocol(String),
    /// The relay can't be reached or went away (DESIGN 10: the tray says so).
    #[error("Link: relay unreachable")]
    RelayUnreachable,
    /// The relay said no, and why.
    #[error("The relay refused this PC: {0}")]
    RelayRefused(String),
    /// The id dialled isn't waiting at the relay.
    #[error("{0} isn't online at the relay.")]
    NotOnline(String),
    /// The other PC couldn't be reached on the network.
    #[error("Link couldn't reach {0}.")]
    Unreachable(String),
    /// An id was dialled, which only a relay can reach, and none is set.
    #[error("Set a relay in Settings, Link to reach a PC by its id.")]
    NoRelay,
}
