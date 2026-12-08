//! Device choices that outlive a call, shared by the desktop call engine (`lk`) and the call UI
//! on both platforms.

/// The remembered camera in a list of `(id, label)`: by NAME first — a V4L2 id is the /dev/videoN
/// number and moves when cameras are plugged in another order — and by id when the name is gone.
pub fn remembered_camera<'a>(
    id: Option<&str>,
    label: Option<&str>,
    list: impl IntoIterator<Item = (&'a str, &'a str)> + Clone,
) -> Option<&'a str> {
    let label = label.filter(|l| !l.is_empty());
    let id = id.filter(|i| !i.is_empty());
    label
        .and_then(|l| list.clone().into_iter().find(|(_, n)| *n == l).map(|(i, _)| i))
        .or_else(|| id.and_then(|want| list.into_iter().find(|(i, _)| *i == want).map(|(i, _)| i)))
}
