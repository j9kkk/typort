//! Shared `Element` bridge that installs the native text-input handler for
//! overlay text fields (find bar, palette). Mirrors the sidebar's
//! `SidebarInputElement`: when painted, it registers GPUI's
//! `ElementInputHandler` for the field's focus handle so typing, paste and
//! IME composition reach [`crate::workspace::WorkspaceView`]'s
//! `EntityInputHandler` with the field's exact bounds.

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, ElementInputHandler, Entity, FocusHandle,
    GlobalElementId, InspectorElementId, LayoutId, Pixels, Window,
};

use crate::workspace::WorkspaceView;

/// Wraps one text-field element and forwards platform text input to the
/// owning workspace view for `focus`.
pub(crate) struct FieldInputElement {
    pub(crate) view: Entity<WorkspaceView>,
    pub(crate) focus: FocusHandle,
    pub(crate) child: AnyElement,
}

impl Element for FieldInputElement {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let layout_id = self.child.request_layout(window, cx);
        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
        window.handle_input(
            &self.focus,
            ElementInputHandler::new(bounds, self.view.clone()),
            cx,
        );
    }
}
