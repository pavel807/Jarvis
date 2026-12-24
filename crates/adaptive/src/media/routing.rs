//! No player-specific rules. A system session can be paused while a different
//! application is producing audio without publishing a Now Playing session.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Selection {
    #[default]
    Auto,
    Session,
    Output(String),
}

pub use island_macos::output::{Output, same_app};

// A preview, notification or audio plug-in must not replace the music
// controls on pause. Keep every output available in explicit cycling.
pub fn preview(id: &str, name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    id.to_ascii_lowercase().contains("quicklook")
        || name.contains("quicklook")
        || name.starts_with("quick look")
}
pub fn pick<'a>(
    choice: &Selection,
    session: bool,
    playing: bool,
    _bundle: Option<&str>,
    outputs: &'a [Output],
) -> Option<&'a Output> {
    if let Selection::Output(id) = choice
        && let Some(o) = outputs.iter().find(|o| o.id == *id)
    {
        return Some(o);
    }
    if session || playing {
        return None;
    }
    outputs.iter().find(|o| !preview(&o.id, &o.name))
}

pub fn next(choice: &Selection, session: bool, outputs: &[Output]) -> Selection {
    match choice {
        Selection::Auto if session && !outputs.is_empty() => Selection::Session,
        Selection::Output(id) => outputs
            .iter()
            .skip_while(|o| o.id != *id)
            .nth(1)
            .map(|o| Selection::Output(o.id.clone()))
            .unwrap_or_default(),
        _ => outputs
            .first()
            .map(|o| Selection::Output(o.id.clone()))
            .unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn output(id: &str) -> Output {
        Output {
            id: id.into(),
            name: id.into(),
            #[cfg(windows)]
            muted: false,
            processes: vec![42],
        }
    }
    #[test]
    fn preview_cannot_displace_player() {
        let outputs = [
            output("com.apple.quicklook.QuickLookUIService"),
            output("org.player"),
        ];
        assert!(pick(&Selection::Auto, false, false, None, &outputs[..1]).is_none());
        assert_eq!(
            pick(&Selection::Auto, false, false, None, &outputs),
            outputs.last()
        );
        assert_eq!(
            pick(
                &Selection::Output(outputs[0].id.clone()),
                true,
                true,
                None,
                &outputs
            ),
            outputs.first()
        );
    }
    #[test]
    fn prefer_live_system_session() {
        let v = [output("org.x")];
        assert!(pick(&Selection::Auto, true, true, Some("org.y"), &v).is_none());
        assert_eq!(pick(&Selection::Auto, false, false, None, &v), v.first());
    }
    #[test]
    fn paused_session_and_different_audio() {
        let v = [output("org.player.helper"), output("org.another")];
        assert_eq!(
            pick(&Selection::Auto, true, false, Some("org.player"), &v),
            None
        );
        assert!(pick(&Selection::Auto, true, false, Some("org.player"), &v[..1]).is_none());
        assert!(!same_app("org.player", "org.player2"));
    }
    #[test]
    fn selection_cycles_and_recovers_on_exit() {
        let v = [output("a"), output("b")];
        let mut choice = Selection::Auto;
        for expected in [
            Selection::Session,
            Selection::Output("a".into()),
            Selection::Output("b".into()),
            Selection::Auto,
        ] {
            choice = next(&choice, true, &v);
            assert_eq!(choice, expected);
        }
        let pinned = Selection::Output("b".into());
        assert_eq!(pick(&pinned, true, true, Some("a"), &v), v.last());
        assert!(pick(&pinned, true, true, Some("a"), &v[..1]).is_none());
    }
}

#[cfg(test)]
#[test]
fn preview_requires_manual_selection() {
    let q = Output {
        id: "com.apple.quicklook.QuickLookUIService".into(),
        name: "QuickLookUIService".into(),
        #[cfg(windows)]
        muted: false,
        processes: vec![8],
    };
    let music = Output {
        id: "org.browser".into(),
        name: "Browser".into(),
        #[cfg(windows)]
        muted: false,
        processes: vec![12],
    };
    let outputs = [q.clone(), music.clone()];
    assert_eq!(
        pick(&Selection::Auto, false, false, None, &outputs),
        Some(&music)
    );
    assert!(pick(&Selection::Auto, false, false, None, &outputs[..1]).is_none());
    assert_eq!(
        pick(
            &Selection::Output(q.id.clone()),
            true,
            false,
            None,
            &outputs
        ),
        Some(&q)
    );
}
