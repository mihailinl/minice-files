//! A right click on `content` that says where it happened (window coordinates), so a context menu opens at the
//! pointer. iced's `mouse_area` has `on_right_press` but no position, and tracking every pointer move in the app
//! would rebuild the window on each one.
use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer;
use iced::advanced::widget::{Operation, Tree};
use iced::advanced::{overlay, Clipboard, Shell, Widget};
use iced::mouse::{self, Cursor};
use iced::{Element, Event, Point, Rectangle, Size, Vector};

pub struct RightClick<'a, M> {
    content: Element<'a, M>,
    on_press: Box<dyn Fn(Point) -> M + 'a>,
}

pub fn right_click<'a, M>(content: impl Into<Element<'a, M>>, on_press: impl Fn(Point) -> M + 'a) -> RightClick<'a, M> {
    RightClick { content: content.into(), on_press: Box::new(on_press) }
}

impl<'a, M> Widget<M, iced::Theme, iced::Renderer> for RightClick<'a, M> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }
    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }
    fn size(&self) -> Size<iced::Length> {
        self.content.as_widget().size()
    }
    fn layout(&mut self, tree: &mut Tree, r: &iced::Renderer, limits: &layout::Limits) -> layout::Node {
        let child = self.content.as_widget_mut().layout(&mut tree.children[0], r, limits);
        layout::Node::with_children(child.size(), vec![child])
    }
    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, r: &iced::Renderer, op: &mut dyn Operation) {
        self.content.as_widget_mut().operate(&mut tree.children[0], layout.children().next().unwrap(), r, op);
    }
    fn update(&mut self, tree: &mut Tree, event: &Event, layout: Layout<'_>, cursor: Cursor, r: &iced::Renderer, c: &mut dyn Clipboard, shell: &mut Shell<'_, M>, v: &Rectangle) {
        if let Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) = event {
            if let Some(p) = cursor.position_over(layout.bounds()) {
                shell.publish((self.on_press)(p));
                shell.capture_event();
                return;
            }
        }
        self.content.as_widget_mut().update(&mut tree.children[0], event, layout.children().next().unwrap(), cursor, r, c, shell, v);
    }
    fn draw(&self, tree: &Tree, r: &mut iced::Renderer, t: &iced::Theme, s: &renderer::Style, layout: Layout<'_>, cursor: Cursor, v: &Rectangle) {
        self.content.as_widget().draw(&tree.children[0], r, t, s, layout.children().next().unwrap(), cursor, v);
    }
    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: Cursor, v: &Rectangle, r: &iced::Renderer) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(&tree.children[0], layout.children().next().unwrap(), cursor, v, r)
    }
    fn overlay<'b>(&'b mut self, tree: &'b mut Tree, layout: Layout<'b>, r: &iced::Renderer, v: &Rectangle, tr: Vector) -> Option<overlay::Element<'b, M, iced::Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(&mut tree.children[0], layout.children().next().unwrap(), r, v, tr)
    }
}

impl<'a, M: 'a> From<RightClick<'a, M>> for Element<'a, M> {
    fn from(w: RightClick<'a, M>) -> Self {
        Element::new(w)
    }
}
