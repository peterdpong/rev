use super::*;

impl Sift {
    pub(super) fn navigate_tab(
        &mut self,
        direction: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.loading || self.workspace_busy || self.submitting {
            return;
        }
        let tabs: Vec<_> = self
            .workspace
            .projects
            .iter()
            .flat_map(|p| &p.tabs)
            .collect();
        if tabs.len() < 2 {
            return;
        }
        let index = tabs
            .iter()
            .position(|tab| Some(&tab.id) == self.workspace.active_tab_id.as_ref());
        let next = index.map_or_else(
            || if direction < 0 { tabs.len() - 1 } else { 0 },
            |index| (index as isize + direction).rem_euclid(tabs.len() as isize) as usize,
        );
        let tab = tabs[next].clone();
        self.close_branch_popover(window, cx);
        self.load_review(tab.request, tab.file, window, cx);
    }
}
