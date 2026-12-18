use collections::HashMap;
use gpui::{Pixels, Point, TouchEvent, TouchId, TouchPhase};

pub(crate) struct TouchPointMap<W> {
    points: HashMap<i32, (W, Point<Pixels>)>,
}

impl<W> TouchPointMap<W> {
    pub(crate) fn new() -> Self {
        Self {
            points: HashMap::default(),
        }
    }

    pub(crate) fn down(
        &mut self,
        id: i32,
        window: W,
        position: Point<Pixels>,
    ) -> (W, TouchEvent)
    where
        W: Clone,
    {
        self.points.insert(id, (window.clone(), position));
        (window, Self::build_event(id, TouchPhase::Started, position))
    }

    pub(crate) fn motion(
        &mut self,
        id: i32,
        position: Point<Pixels>,
    ) -> Option<(W, TouchEvent)>
    where
        W: Clone,
    {
        let (window, last_position) = self.points.get_mut(&id)?;
        *last_position = position;
        Some((
            window.clone(),
            Self::build_event(id, TouchPhase::Moved, position),
        ))
    }

    pub(crate) fn up(
        &mut self,
        id: i32,
        position: Option<Point<Pixels>>,
    ) -> Option<(W, TouchEvent)> {
        let (window, last_position) = self.points.remove(&id)?;
        let position = position.unwrap_or(last_position);
        Some((window, Self::build_event(id, TouchPhase::Ended, position)))
    }

    pub(crate) fn cancel_all(&mut self) -> Vec<(W, TouchEvent)> {
        self.points
            .drain()
            .map(|(id, (window, position))| {
                (
                    window,
                    Self::build_event(id, TouchPhase::Cancelled, position),
                )
            })
            .collect()
    }

    pub(crate) fn retain_windows(&mut self, mut keep: impl FnMut(&W) -> bool) {
        self.points.retain(|_, (window, _)| keep(window));
    }

    fn build_event(id: i32, phase: TouchPhase, position: Point<Pixels>) -> TouchEvent {
        TouchEvent {
            id: TouchId(id as u64),
            phase,
            position,
            predicted_position: None,
            force: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px};

    #[test]
    fn touch_point_map_tracks_down_motion_up_and_cancel_for_multitouch() {
        let mut map = TouchPointMap::new();
        let (w1, ev1) = map.down(1, "win_a", point(px(10.0), px(20.0)));
        assert_eq!(w1, "win_a");
        assert_eq!(ev1.id, TouchId(1));
        assert_eq!(ev1.phase, TouchPhase::Started);
        assert_eq!(ev1.position, point(px(10.0), px(20.0)));
        assert_eq!(ev1.predicted_position, None);
        assert_eq!(ev1.force, None);

        let (wm, ev_m) = map.motion(1, point(px(15.0), px(25.0))).unwrap();
        assert_eq!(wm, "win_a");
        assert_eq!(ev_m.id, TouchId(1));
        assert_eq!(ev_m.phase, TouchPhase::Moved);
        assert_eq!(ev_m.position, point(px(15.0), px(25.0)));
        assert_eq!(ev_m.predicted_position, None);
        assert_eq!(ev_m.force, None);

        // Second finger tracked independently
        let (w2, ev2) = map.down(2, "win_a", point(px(40.0), px(50.0)));
        assert_eq!(w2, "win_a");
        assert_eq!(ev2.id, TouchId(2));
        assert_eq!(ev2.phase, TouchPhase::Started);

        // Up without coordinates uses last known position
        let (wu, ev_u) = map.up(1, None).unwrap();
        assert_eq!(wu, "win_a");
        assert_eq!(ev_u.id, TouchId(1));
        assert_eq!(ev_u.phase, TouchPhase::Ended);
        assert_eq!(ev_u.position, point(px(15.0), px(25.0)));
        assert!(map.up(1, None).is_none());

        // Motion on an ended touch point is ignored
        assert!(map.motion(1, point(px(30.0), px(30.0))).is_none());

        // Up with explicit coordinates (X11 TouchEnd) uses the provided position
        let (_, _) = map.down(3, "win_b", point(px(1.0), px(2.0)));
        let (w3, ev_u3) = map.up(3, Some(point(px(3.0), px(4.0)))).unwrap();
        assert_eq!(w3, "win_b");
        assert_eq!(ev_u3.id, TouchId(3));
        assert_eq!(ev_u3.phase, TouchPhase::Ended);
        assert_eq!(ev_u3.position, point(px(3.0), px(4.0)));

        // Cancel drains remaining active fingers as TouchPhase::Cancelled
        let cancelled = map.cancel_all();
        assert_eq!(cancelled.len(), 1);
        assert_eq!(cancelled[0].0, "win_a");
        assert_eq!(cancelled[0].1.id, TouchId(2));
        assert_eq!(cancelled[0].1.phase, TouchPhase::Cancelled);
        assert_eq!(cancelled[0].1.position, point(px(40.0), px(50.0)));
        assert!(map.cancel_all().is_empty());
    }
}
