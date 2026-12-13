//! Geometry of split panes. Pure functions, no drawing.

use egui::{Rect, Vec2, pos2};
use llmdesk_core::store::{Axis, Node};

pub type PaneId = u64;
pub type Layout = Node<PaneId>;

/// Space between panes, also the grab area for resizing.
pub const GAP: f32 = 6.0;
const MIN_PANE: f32 = 80.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

pub struct Divider {
    pub rect: Rect,
    pub axis: Axis,
    /// Area the split divides, to turn a pointer position into a ratio.
    pub area: Rect,
    /// Which child to follow from the root: `false` is the first one.
    pub path: Vec<bool>,
}

#[derive(Default)]
pub struct Arrangement {
    pub panes: Vec<(PaneId, Rect)>,
    pub dividers: Vec<Divider>,
}

pub fn panes(layout: &Layout) -> Vec<PaneId> {
    match layout {
        Node::Pane(id) => vec![*id],
        Node::Split { first, second, .. } => [panes(first), panes(second)].concat(),
    }
}

pub fn split(layout: &mut Layout, target: PaneId, new: PaneId, axis: Axis) {
    match layout {
        Node::Pane(id) if *id == target => {
            let (first, second) = (Box::new(Node::Pane(target)), Box::new(Node::Pane(new)));
            *layout = Node::Split { axis, ratio: 0.5, first, second };
        }
        Node::Pane(_) => {}
        Node::Split { first, second, .. } => {
            split(first, target, new, axis);
            split(second, target, new, axis);
        }
    }
}

/// The same room for each: up to three in a row, four in two rows.
pub fn side_by_side(panes: &[PaneId]) -> Layout {
    let split = |axis, share: f32, first, second| {
        let (first, second) = (Box::new(side_by_side(first)), Box::new(side_by_side(second)));
        Node::Split { axis, ratio: share, first, second }
    };
    match panes {
        [] => Node::Pane(0),
        [one] => Node::Pane(*one),
        [_, _, _, _] => {
            let row = |two: &[PaneId]| Box::new(side_by_side(two));
            Node::Split { axis: Axis::Column, ratio: 0.5, first: row(&panes[..2]), second: row(&panes[2..]) }
        }
        more => split(Axis::Row, 1.0 / more.len() as f32, &more[..1], &more[1..]),
    }
}

/// Removes a pane; its neighbour takes the space. `None` when it was the last one.
pub fn remove(layout: Layout, target: PaneId) -> Option<Layout> {
    match layout {
        Node::Pane(id) => (id != target).then_some(Node::Pane(id)),
        Node::Split { axis, ratio, first, second } => match (remove(*first, target), remove(*second, target)) {
            (Some(first), Some(second)) => {
                Some(Node::Split { axis, ratio, first: Box::new(first), second: Box::new(second) })
            }
            (rest, None) | (None, rest) => rest,
        },
    }
}

pub fn arrange(layout: &Layout, area: Rect) -> Arrangement {
    let mut result = Arrangement::default();
    place(layout, area, &mut Vec::new(), &mut result);
    result
}

fn place(layout: &Layout, area: Rect, path: &mut Vec<bool>, out: &mut Arrangement) {
    let (axis, ratio, first, second) = match layout {
        Node::Pane(id) => return out.panes.push((*id, area)),
        Node::Split { axis, ratio, first, second } => (*axis, *ratio, first, second),
    };
    // Whole points keep terminal text sharp.
    let (a, divider, b) = match axis {
        Axis::Row => {
            let x = (area.left() + (area.width() - GAP) * ratio).round();
            (
                area.with_max_x(x),
                Rect::from_min_max(pos2(x, area.top()), pos2(x + GAP, area.bottom())),
                area.with_min_x(x + GAP),
            )
        }
        Axis::Column => {
            let y = (area.top() + (area.height() - GAP) * ratio).round();
            (
                area.with_max_y(y),
                Rect::from_min_max(pos2(area.left(), y), pos2(area.right(), y + GAP)),
                area.with_min_y(y + GAP),
            )
        }
    };
    out.dividers.push(Divider { rect: divider, axis, area, path: path.clone() });
    for (child, rect, side) in [(first, a, false), (second, b, true)] {
        path.push(side);
        place(child, rect, path, out);
        path.pop();
    }
}

impl Divider {
    /// The ratio that puts the divider's centre under the pointer, keeping both sides usable.
    pub fn ratio_at(&self, pointer: egui::Pos2) -> f32 {
        let (offset, length) = match self.axis {
            Axis::Row => (pointer.x - self.area.left(), self.area.width()),
            Axis::Column => (pointer.y - self.area.top(), self.area.height()),
        };
        let usable = (length - GAP).max(1.0);
        let min = (MIN_PANE / usable).min(0.5);
        ((offset - GAP / 2.0) / usable).clamp(min, 1.0 - min)
    }
}

pub fn set_ratio(layout: &mut Layout, path: &[bool], value: f32) {
    if let Node::Split { ratio, first, second, .. } = layout {
        match path.split_first() {
            None => *ratio = value,
            Some((false, rest)) => set_ratio(first, rest, value),
            Some((true, rest)) => set_ratio(second, rest, value),
        }
    }
}

/// The closest pane in a direction, measured from the centre of the current one.
pub fn neighbour(panes: &[(PaneId, Rect)], from: PaneId, direction: Direction) -> Option<PaneId> {
    let origin = panes.iter().find(|(id, _)| *id == from)?.1;
    let distance = |rect: &Rect| {
        let Vec2 { x, y } = rect.center() - origin.center();
        // Only panes fully beyond the edge count, so a move never goes diagonally backwards.
        let (beyond, along, across) = match direction {
            Direction::Left => (rect.right() <= origin.left(), -x, y),
            Direction::Right => (rect.left() >= origin.right(), x, y),
            Direction::Up => (rect.bottom() <= origin.top(), -y, x),
            Direction::Down => (rect.top() >= origin.bottom(), y, x),
        };
        beyond.then_some(along + across.abs() * 2.0)
    };
    panes
        .iter()
        .filter_map(|(id, rect)| Some((*id, distance(rect)?)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(id, _)| id)
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect { min: pos2(0.0, 0.0), max: pos2(1006.0, 606.0) };

    /// 1 on the left, 2 above 3 on the right.
    fn sample() -> Layout {
        let mut layout = Node::Pane(1);
        split(&mut layout, 1, 2, Axis::Row);
        split(&mut layout, 2, 3, Axis::Column);
        layout
    }

    #[test]
    fn several_get_the_same_room() {
        let widths = |panes: &[PaneId]| {
            let area = Rect::from_min_size(pos2(0.0, 0.0), Vec2::new(912.0, 606.0));
            let placed = arrange(&side_by_side(panes), area).panes;
            placed.into_iter().map(|(id, rect)| (id, rect.width(), rect.height())).collect::<Vec<_>>()
        };
        let three = widths(&[7, 8, 9]);
        assert_eq!(three.iter().map(|(id, ..)| *id).collect::<Vec<_>>(), [7, 8, 9]);
        assert!(three.iter().all(|(_, width, height)| (width - 300.0).abs() < 4.0 && *height == 606.0), "{three:?}");
        assert!(widths(&[1, 2, 3, 4]).iter().all(|(_, width, height)| (*width, *height) == (453.0, 300.0)));
    }

    #[test]
    fn panes_fill_the_area_without_overlap() {
        let arrangement = arrange(&sample(), AREA);
        assert_eq!(arrangement.panes.len(), 3);
        for (i, (_, a)) in arrangement.panes.iter().enumerate() {
            assert!(AREA.contains_rect(*a));
            assert!(arrangement.panes[i + 1..].iter().all(|(_, b)| !a.intersects(*b)));
        }
        let sizes: Vec<Vec2> = arrangement.panes.iter().map(|(_, r)| r.size()).collect();
        assert_eq!(sizes, [Vec2::new(500.0, 606.0), Vec2::new(500.0, 300.0), Vec2::new(500.0, 300.0)]);
    }

    #[test]
    fn removing_a_pane_gives_its_space_to_the_neighbour() {
        let layout = remove(sample(), 2).unwrap();
        assert_eq!(panes(&layout), [1, 3]);
        assert_eq!(remove(Node::Pane(1), 1), None);
        assert_eq!(panes(&remove(sample(), 99).unwrap()), [1, 2, 3]);
    }

    #[test]
    fn focus_moves_to_the_visible_neighbour() {
        let panes = arrange(&sample(), AREA).panes;
        assert_eq!(neighbour(&panes, 3, Direction::Up), Some(2));
        assert_eq!(neighbour(&panes, 3, Direction::Left), Some(1));
        assert!(matches!(neighbour(&panes, 1, Direction::Right), Some(2 | 3)));
        assert_eq!(neighbour(&panes, 1, Direction::Left), None);
    }

    #[test]
    fn dividers_can_be_dragged_but_not_past_the_minimum() {
        let mut layout = sample();
        let arrangement = arrange(&layout, AREA);
        let inner = &arrangement.dividers[1];
        assert_eq!(inner.path, [true]);
        set_ratio(&mut layout, &inner.path, inner.ratio_at(pos2(700.0, 153.0)));
        assert_eq!(arrange(&layout, AREA).panes[1].1.height(), 150.0);
        set_ratio(&mut layout, &[true], inner.ratio_at(pos2(700.0, -50.0)));
        assert_eq!(arrange(&layout, AREA).panes[1].1.height(), MIN_PANE);
    }
}
