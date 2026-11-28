//! Revisions: the number a request is made at, and whether its reply still applies. A request takes a ticket
//! ([`Revisions::issue`]), and its reply applies only while the ticket is the latest. A newer request makes the older
//! replies stale, and so does [`Revisions::supersede`], for a change of what was asked for that needs no request of its
//! own (a folder changed, a query was cleared). A stale reply is dropped, so it never stands for the newer request.
//! Qt-free: the desktop keeps one per model, and the tickets travel to the Qt thread with each request's reply.

/// A request's ticket: the revision it was made at. It goes with the request, and the reply checks it with
/// [`Revisions::is_latest`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ticket(u64);

/// The revisions of one target (a listing, a model's data): each request takes the next one, and only the latest ticket
/// applies.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Revisions {
    /// The last revision handed out, by a request or a supersede. The latest ticket is the one at this number.
    last: u64,
}

impl Revisions {
    /// A request's ticket: the next revision, which is now the latest. Every earlier ticket is stale.
    pub fn issue(&mut self) -> Ticket {
        self.supersede();
        Ticket(self.last)
    }

    /// The target changed without a request: every ticket handed out so far is stale.
    pub fn supersede(&mut self) {
        self.last += 1;
    }

    /// Whether `ticket` is the latest, so its reply applies.
    pub fn is_latest(&self, ticket: Ticket) -> bool {
        ticket.0 == self.last
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_latest_request_applies_and_the_older_ones_do_not() {
        let mut revisions = Revisions::default();
        let first = revisions.issue();
        assert!(revisions.is_latest(first));
        let second = revisions.issue();
        assert!(!revisions.is_latest(first), "a newer request makes the older reply stale");
        assert!(revisions.is_latest(second));
    }

    #[test]
    fn a_supersede_makes_the_pending_reply_stale_without_a_request() {
        let mut revisions = Revisions::default();
        let asked = revisions.issue();
        revisions.supersede();
        assert!(!revisions.is_latest(asked), "a change of the target drops what was asked for");
        let again = revisions.issue();
        assert!(revisions.is_latest(again));
        assert!(!revisions.is_latest(asked));
    }

    #[test]
    fn a_fresh_target_has_no_ticket_that_applies() {
        let mut revisions = Revisions::default();
        let asked = revisions.issue();
        let fresh = Revisions::default();
        assert!(!fresh.is_latest(asked), "a ticket belongs to the target it was made for");
    }
}
