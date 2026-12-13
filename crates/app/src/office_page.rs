//! The office: the same agents as everywhere else, as small people one can visit.

use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{
    Align2, Color32, ColorImage, CornerRadius, CursorIcon, FontId, Pos2, Rect, Response, RichText, Sense, Shape,
    Stroke, StrokeKind, TextureHandle, TextureOptions, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2,
};
use llmdesk_core::launch::Kind;
use llmdesk_core::store;
use llmdesk_office::{Area, Bubble, Doing, Dropped, Guest, LEAST, Label, Office, Sim, Switches, TILE, Thing};
use llmdesk_rich::bold;

use crate::app::Action;
use crate::icons;
use crate::theme::{Motion, Theme};
use crate::widgets::{dim, elided_font, kind_icon, menu_item, menu_width, primary_button, symbol, tokens};
use crate::window::local_hours;

const HEADER: f32 = 56.0;
const PAPER: Color32 = Color32::from_rgb(0xfd, 0xfa, 0xf2);
const INK: Color32 = Color32::from_rgb(0x2a, 0x22, 0x33);

/// Someone in the office, and what to write on their sign.
pub struct Visitor {
    pub guest: Guest,
    pub title: String,
    pub kind: Kind,
}

/// Shown when the pointer rests on someone.
pub struct Details {
    pub project: String,
    pub model: String,
    pub activity: String,
    pub elapsed: String,
    pub context: u64,
}

/// Someone told someone something.
pub struct Talk {
    pub from: String,
    pub to: String,
    pub text: String,
}

#[derive(Default)]
pub struct OfficePage {
    office: Option<Office>,
    texture: Option<TextureHandle>,
    picture: Arc<ColorImage>,
    painted: Option<Instant>,
    /// The next picture is due this long after the last one.
    rest: Duration,
    /// Between the pointer and the feet of whoever is carried.
    grip: Vec2,
}

/// How the picture lies on the screen.
#[derive(Clone, Copy)]
struct View {
    corner: Pos2,
    /// Points for each pixel of the picture.
    scale: f32,
}

impl View {
    fn at(self, x: f32, y: f32) -> Pos2 {
        self.corner + vec2(x, y) * self.scale
    }

    fn rect(self, (x, y, width, height): Area) -> Rect {
        Rect::from_min_size(self.at(x as f32, y as f32), vec2(width as f32, height as f32) * self.scale)
    }
}

impl OfficePage {
    /// Whether nobody looked for so long that messages are old by now.
    pub fn was_away(&self) -> bool {
        self.painted.is_none_or(|at| at.elapsed() > Duration::from_secs(3))
    }

    /// `saved` is changed in place. The caller saves it.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        (visitors, talks): (&[Visitor], Vec<Talk>),
        details: &dyn Fn(&str) -> Details,
        saved: &mut store::Office,
        (theme, motion): (&Theme, Motion),
    ) -> Vec<Action> {
        let mut actions = Vec::new();
        let area = ui.available_rect_before_wrap();
        ui.painter().rect_filled(area, 8.0, theme.surface);
        header(ui, area, visitors, theme, &mut actions);

        let place = area.with_min_y(area.top() + HEADER).shrink2(vec2(10.0, 0.0)).with_max_y(area.bottom() - 10.0);
        let density = ui.ctx().pixels_per_point();
        let (width, height) = (place.width() * density, place.height() * density);
        let least = ((LEAST.0 * TILE) as f32, (LEAST.1 * TILE) as f32);
        let mut scale = (width / least.0).min(height / least.1).floor().max(1.0);
        let size = |scale: f32| ((width / scale) as i32, (height / scale) as i32);
        // Further away when there are more people than desks, as long as they can still be recognised.
        let people = visitors.iter().filter(|visitor| visitor.guest.parent.is_none()).count();
        while scale > 2.0 && Office::desks_in(size(scale).0, size(scale).1) < people {
            scale -= 1.0;
        }
        let wanted = size(scale);

        let mut office = self.office.take().unwrap_or_else(|| {
            let switches = Switches { lamps: saved.lamps, open: saved.open_windows.clone() };
            Office::new(wanted.0, wanted.1, Sim::new(saved.desks.clone()), switches)
        });
        office.resize(wanted.0, wanted.1);
        office.calm = motion.reduced;
        for talk in talks {
            office.sim.tell(&talk.from, &talk.to, &talk.text);
        }
        self.go_on(ui, &mut office, visitors);

        let size = vec2(office.size().0 as f32, office.size().1 as f32) * (scale / density);
        // On whole pixels of the screen, so that all squares have the same size.
        let corner = ((place.center() - size / 2.0).to_vec2() * density).round() / density;
        let view = View { corner: corner.to_pos2(), scale: scale / density };
        let rect = Rect::from_min_size(view.corner, size);
        if let Some(texture) = &self.texture {
            egui::Image::new((texture.id(), size)).corner_radius(CornerRadius::same(6)).paint_at(ui, rect);
        }
        let mut ui = ui.new_child(UiBuilder::new().id_salt("room").max_rect(rect));
        ui.set_clip_rect(rect.intersect(ui.clip_rect()));
        let hovered = self.touch(&ui, &mut office, visitors, view, (details, theme), &mut actions);

        let mut signs: Vec<Rect> = Vec::new();
        for label in office.labels() {
            let busy = !label.person.is_helper() && label.person.doing != Doing::Idle;
            let shown = hovered.as_ref() == Some(&label.person.id);
            if let Some(visitor) = find(visitors, &label.person.id).filter(|_| busy && !shown) {
                signs.push(sign(&ui, &label, visitor, view, &signs, false));
            }
        }
        for label in office.labels() {
            if let Some(bubble) = &label.bubble {
                draw_bubble(&ui, bubble, view.at(label.x, label.y), office.sim.now, theme);
            }
        }
        if let Some(label) = office.labels().find(|label| hovered.as_ref() == Some(&label.person.id))
            && let Some(visitor) = find(visitors, &label.person.id)
        {
            sign(&ui, &label, visitor, view, &[], true);
        }
        carried(&ui, &office, visitors, view, theme);
        if visitors.is_empty() {
            let text = "Nobody is here yet. Start a conversation, and its agent comes in through the door.";
            let galley = ui.painter().layout(text.into(), FontId::proportional(14.5), INK, 320.0);
            let paper = Rect::from_center_size(rect.center(), galley.size() + vec2(36.0, 26.0));
            ui.painter().rect_filled(paper, 10.0, PAPER);
            ui.painter().galley(paper.min + vec2(18.0, 13.0), galley, INK);
        }

        saved.lamps = office.switches.lamps;
        saved.open_windows.clone_from(&office.switches.open);
        saved.desks.clone_from(&office.sim.assigned);
        self.office = Some(office);
        actions
    }

    /// Moves everyone on and paints the next picture, if it is time for one. The window is drawn more
    /// often than that, for example while the pointer moves.
    fn go_on(&mut self, ui: &Ui, office: &mut Office, visitors: &[Visitor]) {
        let since = self.painted.map_or(Duration::MAX, |at| at.elapsed());
        let size = [office.size().0 as usize, office.size().1 as usize];
        let resized = self.picture.resolution() != size;
        let carried = office.sim.carried(&office.room).is_some();
        if since.saturating_add(Duration::from_millis(4)) >= self.rest || resized || carried {
            let guests: Vec<Guest> = visitors.iter().map(|visitor| visitor.guest.clone()).collect();
            office.update(&guests);
            self.rest = office.tick(since.as_secs_f32().min(3600.0), local_hours());
            self.painted = Some(Instant::now());
            let colors = office.paint().pixels.iter().map(|rgb| {
                let [_, red, green, blue] = rgb.to_be_bytes();
                Color32::from_rgb(red, green, blue)
            });
            // The last picture has reached the graphics card by now, so its memory can be used again.
            match Arc::get_mut(&mut self.picture).filter(|_| !resized) {
                Some(picture) => picture.pixels_mut().iter_mut().zip(colors).for_each(|(old, new)| *old = new),
                None => self.picture = Arc::new(ColorImage::new(size, colors.collect())),
            }
            match &mut self.texture {
                Some(texture) => texture.set(self.picture.clone(), TextureOptions::NEAREST),
                None => {
                    let texture = ui.ctx().load_texture("office", self.picture.clone(), TextureOptions::NEAREST);
                    self.texture = Some(texture);
                }
            }
        }
        let passed = self.painted.map_or(Duration::ZERO, |at| at.elapsed());
        ui.ctx().request_repaint_after(self.rest.saturating_sub(passed));
    }

    /// Everything the pointer and the keyboard can reach. Returns who is under the pointer.
    fn touch(
        &mut self,
        ui: &Ui,
        office: &mut Office,
        visitors: &[Visitor],
        view: View,
        (details, theme): (&dyn Fn(&str) -> Details, &Theme),
        actions: &mut Vec<Action>,
    ) -> Option<String> {
        let mut hovered = None;
        for (thing, area) in office.things() {
            let id = ui.scope_id().with(&thing);
            let hint = match &thing {
                Thing::Person(person) => {
                    let response = ui.interact(view.rect(area), id, Sense::click_and_drag());
                    let Some(visitor) = find(visitors, person) else { continue };
                    if response.hovered() || response.has_focus() {
                        hovered = Some(person.clone());
                    }
                    self.hold(&response, person, office, view, actions);
                    talk_to(&response, visitor, details, theme, actions);
                    continue;
                }
                Thing::Lamp(lamp) | Thing::Switch(lamp) if office.switches.lamps[*lamp] => "Turn off the light",
                Thing::Lamp(_) | Thing::Switch(_) => "Turn on the light",
                Thing::Window(window) if office.switches.open[*window] => "Close the window",
                Thing::Window(_) => "Open the window",
                Thing::Door => "Start a new conversation",
            };
            let response = ui.interact(view.rect(area), id, Sense::click());
            response.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, hint));
            if response.hovered() || response.has_focus() {
                let around = view.rect(area).expand(2.0);
                ui.painter().rect_stroke(around, 4.0, Stroke::new(1.5, PAPER.gamma_multiply(0.8)), StrokeKind::Inside);
            }
            if response.clicked() {
                match thing {
                    Thing::Door => actions.push(Action::NewChat(None)),
                    _ => office.press(&thing),
                }
                self.rest = Duration::ZERO;
                ui.ctx().request_repaint();
            }
            response.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(hint);
        }
        hovered
    }

    /// Picking someone up, and putting them down somewhere else.
    fn hold(&mut self, response: &Response, id: &str, office: &mut Office, view: View, actions: &mut Vec<Action>) {
        let pointer = response.interact_pointer_pos().map(|at| (at - view.corner) / view.scale);
        // The pointer has already moved a little when a press turns out to be a drag.
        let pressed = || response.ctx.input(|i| i.pointer.press_origin()).map(|at| (at - view.corner) / view.scale);
        if response.drag_started()
            && let (Some(pressed), Some(one)) = (pressed(), office.sim.people.iter().find(|one| one.id == id))
        {
            self.grip = vec2(one.x, one.y) - pressed;
            office.sim.grab(id);
        }
        if let (true, Some(pointer)) = (response.dragged(), pointer) {
            let (width, height) = office.size();
            let feet = pointer + self.grip;
            office.sim.carry(feet.x.clamp(8.0, width as f32 - 8.0), feet.y.clamp(26.0, height as f32 - 2.0));
            response.ctx.set_cursor_icon(CursorIcon::Grabbing);
            response.ctx.request_repaint();
        }
        if response.drag_stopped()
            && let Some((id, below)) = office.sim.drop(&office.room)
        {
            match below {
                Dropped::On(other) => actions.push(Action::HandOver(id, other)),
                Dropped::Door => actions.push(Action::SendHome(id)),
                Dropped::Desk(_) | Dropped::Nowhere => {}
            }
            self.rest = Duration::ZERO;
            response.ctx.request_repaint();
        }
    }
}

fn find<'a>(visitors: &'a [Visitor], id: &str) -> Option<&'a Visitor> {
    visitors.iter().find(|visitor| visitor.guest.id == id)
}

fn header(ui: &mut Ui, area: Rect, visitors: &[Visitor], theme: &Theme, actions: &mut Vec<Action>) {
    let middle = area.top() + HEADER / 2.0;
    let left = pos2(area.left() + 22.0, middle);
    let title = ui.painter().text(left, Align2::LEFT_CENTER, "Office", bold(24.0), theme.text);
    let mut counts = [0; 4];
    for visitor in visitors {
        let place = match visitor.guest.doing {
            Doing::Waiting => 0,
            Doing::Idle => 2,
            Doing::Failed | Doing::Asleep => 3,
            _ => 1,
        };
        counts[place] += 1;
    }
    let mut x = title.right() + 18.0;
    let work = theme.kind(Kind::Antigravity);
    let signs =
        [(theme.accent, "waiting for you"), (work, "at work"), (theme.good, "free"), (theme.danger, "stopped early")];
    for (count, (color, text)) in counts.into_iter().zip(signs).filter(|(count, _)| *count > 0) {
        ui.painter().circle_filled(pos2(x + 4.0, middle + 2.0), 4.0, color);
        let (at, font) = (pos2(x + 14.0, middle + 2.0), FontId::proportional(13.0));
        let drawn = ui.painter().text(at, Align2::LEFT_CENTER, format!("{count} {text}"), font, theme.dim);
        x = drawn.right() + 16.0;
    }
    let new = Rect::from_min_size(pos2(area.right() - 172.0, middle - 16.0), vec2(150.0, 32.0));
    let mut top = ui.new_child(UiBuilder::new().id_salt("new").max_rect(new));
    if primary_button(&mut top, "New conversation", theme).clicked() {
        actions.push(Action::NewChat(None));
    }
}

/// Clicks, the menu and the card of one person.
fn talk_to(
    response: &Response,
    visitor: &Visitor,
    details: &dyn Fn(&str) -> Details,
    theme: &Theme,
    actions: &mut Vec<Action>,
) {
    let id = &visitor.guest.id;
    response.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, &visitor.title));
    if response.clicked() {
        actions.push(Action::ShowAgent(id.clone()));
    }
    response.context_menu(|ui| {
        menu_width(ui);
        if menu_item(ui, icons::CHAT, "Open", theme) {
            actions.push(Action::ShowAgent(id.clone()));
        }
        if visitor.guest.parent.is_none() && menu_item(ui, icons::CLOSE, "Stop and close…", theme) {
            actions.push(Action::SendHome(id.clone()));
        }
    });
    if !response.dragged() {
        let response = response.clone().on_hover_cursor(CursorIcon::PointingHand);
        response.on_hover_ui(|ui| card(ui, visitor, &details(id), theme));
    }
}

fn card(ui: &mut Ui, visitor: &Visitor, details: &Details, theme: &Theme) {
    ui.set_max_width(300.0);
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
        symbol(ui.painter(), rect.center(), kind_icon(visitor.kind), 14.0, theme.kind(visitor.kind));
        ui.label(RichText::new(&visitor.title).font(bold(14.5)));
    });
    let about = [details.project.as_str(), details.model.as_str()].into_iter().filter(|text| !text.is_empty());
    let about = about.collect::<Vec<_>>().join("  ·  ");
    if !about.is_empty() {
        ui.label(dim(about, theme));
    }
    let now = [details.activity.as_str(), details.elapsed.as_str()].into_iter().filter(|text| !text.is_empty());
    let now = now.collect::<Vec<_>>().join("  ·  ");
    if !now.is_empty() {
        ui.label(now);
    }
    if details.context > 0 {
        ui.label(dim(format!("{} tokens in the conversation", tokens(details.context)), theme));
    }
}

/// The name below the feet, under those of others that are already there.
fn sign(ui: &Ui, label: &Label<'_>, visitor: &Visitor, view: View, others: &[Rect], whole: bool) -> Rect {
    let width = if whole { 260.0 } else { 58.0 * view.scale };
    let text = elided_font(ui.painter(), &visitor.title, FontId::proportional(11.5), PAPER, width);
    let at = view.at(label.x, label.person.y + 3.0);
    let mut rect = Rect::from_center_size(at + vec2(0.0, text.size().y / 2.0), text.size() + vec2(10.0, 3.0));
    while let Some(other) = others.iter().find(|other| other.intersects(rect)) {
        rect = rect.translate(vec2(0.0, other.bottom() + 1.0 - rect.top()));
    }
    ui.painter().rect_filled(rect, 5.0, INK.gamma_multiply(if whole { 0.95 } else { 0.72 }));
    ui.painter().galley(rect.min + vec2(5.0, 1.5), text, PAPER);
    rect
}

fn draw_bubble(ui: &Ui, bubble: &Bubble, tip: Pos2, now: f64, theme: &Theme) {
    let painter = ui.painter();
    let paper = |size: Vec2, color: Color32| {
        let room = ui.clip_rect().shrink(4.0);
        let left = (tip.x - size.x / 2.0).min(room.right() - size.x).max(room.left());
        let rect = Rect::from_min_size(pos2(left, tip.y - size.y - 5.0), size);
        painter.rect_filled(rect.translate(vec2(0.0, 1.5)), 7.0, Color32::from_black_alpha(60));
        painter.rect_filled(rect, 7.0, color);
        let foot = vec![tip + vec2(-4.0, -5.5), tip + vec2(4.0, -5.5), tip];
        painter.add(Shape::convex_polygon(foot, color, Stroke::NONE));
        rect
    };
    match bubble {
        Bubble::Thinking => {
            let rect = paper(vec2(30.0, 17.0), PAPER);
            let lit = (now * 2.5) as i64 % 3;
            for dot in 0..3 {
                let center = rect.center() + vec2((dot as f32 - 1.0) * 7.5, 0.0);
                let (radius, strength) = if dot == lit { (2.6, 1.0) } else { (2.0, 0.4) };
                painter.circle_filled(center, radius, INK.gamma_multiply(strength));
            }
        }
        Bubble::Calling => {
            let rect = paper(vec2(20.0, 22.0), theme.accent);
            let ink = if theme.dark { theme.chrome } else { theme.raised };
            painter.text(rect.center(), Align2::CENTER_CENTER, "!", bold(16.0), ink);
        }
        Bubble::Failed => {
            let rect = paper(vec2(24.0, 21.0), PAPER);
            symbol(painter, rect.center(), icons::WARNING, 12.5, Color32::from_rgb(0xc2, 0x3b, 0x33));
        }
        Bubble::Asleep => {
            for letter in 0..3 {
                let rise = (now as f32 * 0.4 + letter as f32 / 3.0).fract();
                let at = tip + vec2(6.0 + rise * 14.0, -rise * 26.0);
                let color = PAPER.gamma_multiply(((1.0 - rise) * 1.4).min(1.0));
                painter.text(at, Align2::CENTER_CENTER, "z", bold((10.0 + rise * 5.0).round()), color);
            }
        }
        Bubble::Says(text) => {
            let galley = painter.layout(text.clone(), FontId::proportional(12.5), INK, 200.0);
            let rect = paper(galley.size() + vec2(18.0, 10.0), PAPER);
            painter.galley(rect.min + vec2(9.0, 5.0), galley, INK);
        }
    }
}

/// Says what happens when the user lets go here.
fn carried(ui: &Ui, office: &Office, visitors: &[Visitor], view: View, theme: &Theme) {
    let Some((person, below)) = office.sim.carried(&office.room) else { return };
    let area = |wanted: &Thing| office.things().into_iter().find(|(thing, _)| thing == wanted).map(|(_, area)| area);
    let (text, mark) = match below {
        Dropped::Desk(desk) => ("Give this desk".to_owned(), Some(office.desk_area(desk))),
        Dropped::Door => ("Stop and close".to_owned(), area(&Thing::Door)),
        Dropped::On(id) => {
            let name = find(visitors, &id).map_or("them", |visitor| visitor.title.as_str());
            (format!("Hand over to “{name}”"), area(&Thing::Person(id.clone())))
        }
        Dropped::Nowhere => return,
    };
    if let Some(area) = mark {
        ui.painter().rect_stroke(view.rect(area).expand(2.0), 5.0, Stroke::new(2.0, theme.accent), StrokeKind::Inside);
    }
    let text = elided_font(ui.painter(), &text, FontId::proportional(13.0), theme.text, 260.0);
    let at = view.at(person.x, person.y + 6.0);
    let rect = Rect::from_center_size(at + vec2(0.0, 14.0), text.size() + vec2(18.0, 10.0));
    ui.painter().rect(rect, 7.0, theme.raised, Stroke::new(1.0, theme.line), StrokeKind::Inside);
    ui.painter().galley(rect.min + vec2(9.0, 5.0), text, theme.text);
}
