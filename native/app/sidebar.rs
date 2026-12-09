use super::controls::*;
use super::popover::*;
use super::{Rev, decode};
use crate::model::{
    LocalBranchItem, LocalQueue, PullRequestQueue, PullRequestQueueItem, PullRequestQueueRole,
    ReviewRequest, WorkingTreeQueueItem,
};
use crate::theme::*;
use crate::workspace_state::{Project, ReviewTab, TabKind, extract_pr_number};
use gpui_kit::assets::IconName;
use gpui_kit::base::{Button as BaseButton, Popover, Popup};
use gpui_kit::component::{
    Icon, Sizable,
    input::{Input, InputEvent, InputState},
    text::{TextView, TextViewStyle},
};
use gpui_kit::prelude::*;
use gpui_kit::*;
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub(super) const SIDEBAR_WIDTH: f32 = 252.;
const HOVER_CARD_WIDTH: f32 = 340.;
const HOVER_OPEN_DELAY: Duration = Duration::from_millis(220);
const HOVER_CLOSE_DELAY: Duration = Duration::from_millis(140);

pub(super) struct ReviewQueueState {
    pub(super) local: HashMap<String, LocalQueue>,
    pub(super) local_loading: HashSet<String>,
    pub(super) local_epoch: HashMap<String, u64>,
    pub(super) pull_requests: HashMap<String, PullRequestQueue>,
    pub(super) pull_requests_loading: HashSet<String>,
    pub(super) pull_requests_epoch: HashMap<String, u64>,
    pub(super) importing_pr: Option<(String, usize)>,
    pub(super) prs_collapsed: bool,
    pub(super) branches_collapsed: bool,
    pub(super) custom_collapsed: bool,
    pub(super) filter_input: Entity<InputState>,
    pub(super) repo_switcher_open: bool,
    pub(super) repo_switcher_focus: FocusHandle,
}

impl ReviewQueueState {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Rev>) -> (Self, Subscription) {
        let filter_input = cx.new(|cx| InputState::new(window, cx).placeholder("Filter PRs & branches…"));
        let subscription = cx.subscribe_in(&filter_input, window, |this, _, event, window, cx| {
            match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => {
                    this.focus.focus(window, cx);
                }
                _ => {}
            }
        });
        let state = Self {
            local: HashMap::new(),
            local_loading: HashSet::new(),
            local_epoch: HashMap::new(),
            pull_requests: HashMap::new(),
            pull_requests_loading: HashSet::new(),
            pull_requests_epoch: HashMap::new(),
            importing_pr: None,
            prs_collapsed: false,
            branches_collapsed: false,
            custom_collapsed: false,
            filter_input,
            repo_switcher_open: false,
            repo_switcher_focus: cx.focus_handle(),
        };
        (state, subscription)
    }

    pub(super) fn filter_query(&self, cx: &App) -> String {
        self.filter_input.read(cx).value().trim().to_string()
    }
}

pub(super) fn matches_filter(query: &str, fields: &[&str]) -> bool {
    let query = query.trim();
    if query.is_empty() {
        return true;
    }
    query.split_whitespace().all(|token| {
        let token = token.to_ascii_lowercase();
        fields
            .iter()
            .any(|field| field.to_ascii_lowercase().contains(&token))
    })
}

fn short_ref_name(name: &str) -> &str {
    let name = name
        .strip_prefix("refs/heads/")
        .or_else(|| name.strip_prefix("refs/remotes/"))
        .unwrap_or(name);
    name.strip_prefix("origin/").unwrap_or(name)
}

pub(super) fn visible_local_branches(queue: &LocalQueue) -> Vec<&LocalBranchItem> {
    queue
        .branches
        .iter()
        .filter(|branch| !(branch.is_default && branch.ahead == 0))
        .collect()
}

pub(super) fn custom_tabs<'a>(
    project: &'a Project,
    local: Option<&LocalQueue>,
    prs: Option<&PullRequestQueue>,
) -> Vec<&'a ReviewTab> {
    let visible_branches: HashSet<&str> = local
        .map(|queue| {
            visible_local_branches(queue)
                .into_iter()
                .map(|branch| branch.name.as_str())
                .collect()
        })
        .unwrap_or_default();
    let queued_prs: HashSet<usize> = prs
        .map(|queue| queue.items.iter().map(|pr| pr.number).collect())
        .unwrap_or_default();

    project
        .tabs
        .iter()
        .filter(|tab| match tab.kind {
            TabKind::Current => false,
            TabKind::Pr => tab
                .request
                .head
                .as_deref()
                .and_then(extract_pr_number)
                .and_then(|num| num.parse::<usize>().ok())
                .is_none_or(|num| !queued_prs.contains(&num)),
            TabKind::Branch => tab
                .request
                .head
                .as_deref()
                .map(|head| head.strip_prefix("refs/heads/").unwrap_or(head))
                .is_none_or(|name| !visible_branches.contains(name)),
        })
        .collect()
}

fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = month as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + (day as u64) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + (doe as i64) - 719_468
}

fn parse_iso8601_unix_secs(iso: &str) -> Option<i64> {
    let bytes = iso.as_bytes();
    if bytes.len() < 19 || bytes[4] != b'-' || bytes[7] != b'-' || bytes[13] != b':' || bytes[16] != b':' {
        return None;
    }
    let year: i64 = iso.get(0..4)?.parse().ok()?;
    let month: u32 = iso.get(5..7)?.parse().ok()?;
    let day: u32 = iso.get(8..10)?.parse().ok()?;
    let hour: i64 = iso.get(11..13)?.parse().ok()?;
    let minute: i64 = iso.get(14..16)?.parse().ok()?;
    let second: i64 = iso.get(17..19)?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }

    let mut rest = &iso[19..];
    if let Some(after_dot) = rest.strip_prefix('.') {
        let frac_len = after_dot.bytes().take_while(|b| b.is_ascii_digit()).count();
        rest = &after_dot[frac_len..];
    }

    let tz_offset_secs: i64 = if rest.is_empty() || rest == "Z" || rest == "z" {
        0
    } else if rest.len() >= 6 && (rest.starts_with('+') || rest.starts_with('-')) {
        let sign: i64 = if rest.starts_with('+') { 1 } else { -1 };
        let tz_h: i64 = rest.get(1..3)?.parse().ok()?;
        let tz_m: i64 = if rest.as_bytes().get(3) == Some(&b':') {
            rest.get(4..6)?.parse().ok()?
        } else {
            rest.get(3..5)?.parse().ok()?
        };
        sign * (tz_h * 3600 + tz_m * 60)
    } else {
        return None;
    };

    let days = days_from_civil(year, month, day);
    Some(days * 86_400 + hour * 3600 + minute * 60 + second - tz_offset_secs)
}

fn format_relative_time_from(iso: &str, now_secs: i64) -> Option<String> {
    let ts = parse_iso8601_unix_secs(iso)?;
    let delta = (now_secs - ts).max(0);
    let text = if delta < 60 {
        "just now".to_string()
    } else if delta < 3600 {
        format!("{}m ago", delta / 60)
    } else if delta < 86_400 {
        format!("{}h ago", delta / 3600)
    } else if delta < 86_400 * 14 {
        format!("{}d ago", delta / 86_400)
    } else if delta < 86_400 * 60 {
        format!("{}w ago", delta / (86_400 * 7))
    } else if delta < 86_400 * 365 {
        format!("{}mo ago", delta / (86_400 * 30))
    } else {
        format!("{}y ago", delta / (86_400 * 365))
    };
    Some(text)
}

fn format_relative_time(iso: &str) -> Option<String> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs() as i64;
    format_relative_time_from(iso, now)
}

#[derive(Default)]
struct QueueHoverState {
    open: bool,
    trigger_hovered: bool,
    content_hovered: bool,
    pending_task: Option<Task<()>>,
}

impl QueueHoverState {
    fn update_hover(&mut self, suppressed: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_task = None;
        if suppressed {
            if self.open {
                self.open = false;
                cx.notify();
            }
            return;
        }
        if self.trigger_hovered || self.content_hovered {
            if !self.open {
                self.pending_task = Some(cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(HOVER_OPEN_DELAY).await;
                    let _ = this.update_in(cx, |state, _, cx| {
                        if state.trigger_hovered || state.content_hovered {
                            state.open = true;
                            cx.notify();
                        }
                    });
                }));
            }
        } else if self.open {
            self.pending_task = Some(cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(HOVER_CLOSE_DELAY).await;
                let _ = this.update_in(cx, |state, _, cx| {
                    if !state.trigger_hovered && !state.content_hovered {
                        state.open = false;
                        cx.notify();
                    }
                });
            }));
        }
    }
}

#[derive(IntoElement)]
struct QueueHoverCard {
    id: SharedString,
    suppressed: bool,
    trigger: AnyElement,
    card: Box<dyn FnOnce(&mut Window, &mut App) -> Div>,
}

impl QueueHoverCard {
    fn new(
        id: impl Into<SharedString>,
        suppressed: bool,
        trigger: impl IntoElement,
        card: impl FnOnce(&mut Window, &mut App) -> Div + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            suppressed,
            trigger: trigger.into_any_element(),
            card: Box::new(card),
        }
    }
}

impl RenderOnce for QueueHoverCard {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(
            (ElementId::from(self.id.clone()), "queue-hover"),
            cx,
            |_, _| QueueHoverState::default(),
        );
        let suppressed = self.suppressed;
        let open = !suppressed && state.read(cx).open;
        let motion = PopoverMotion::new(format!("{}-motion", self.id), open, window, cx);

        let popup = Popup::new(
            self.id.clone(),
            div()
                .id(SharedString::from(format!("{}-trigger", self.id)))
                .w_full()
                .min_w_0()
                .child(self.trigger)
                .on_hover(window.listener_for(&state, move |state, hovered, window, cx| {
                    state.trigger_hovered = *hovered;
                    state.update_hover(suppressed, window, cx);
                })),
        )
        .w_full()
        .min_w_0()
        .anchor(Anchor::LeftCenter)
        .offset(px(8.));

        if !motion.visible() {
            return popup;
        }

        let card = (self.card)(window, cx)
            .id(SharedString::from(format!("{}-card", self.id)))
            .debug_selector({
                let id = self.id.clone();
                move || format!("{id}-card")
            })
            .on_hover(window.listener_for(&state, move |state, hovered, window, cx| {
                state.content_hovered = *hovered;
                state.update_hover(suppressed, window, cx);
            }));

        popup.content(motion.apply(card))
    }
}

fn hover_card_surface() -> Div {
    popover_surface()
        .w(px(HOVER_CARD_WIDTH))
        .px(px(10.))
        .py(px(8.))
        .gap(px(6.))
        .text_size(px(12.))
        .line_height(px(16.))
        .whitespace_normal()
}

fn subtle_badge(text: impl Into<SharedString>, color: u32) -> Div {
    div()
        .px(px(5.))
        .py(px(1.))
        .rounded(px(4.))
        .bg(rgb(HOVER))
        .border_1()
        .border_color(rgb(BORDER))
        .text_size(px(10.))
        .line_height(px(13.))
        .text_color(rgb(color))
        .flex_shrink_0()
        .child(text.into())
}

fn queue_row(id: impl Into<ElementId>, selected: bool) -> Stateful<Div> {
    row()
        .id(id)
        .w_full()
        .min_w_0()
        .h(px(LIST_ROW_HEIGHT))
        .flex_shrink_0()
        .gap(px(UI_SPACING))
        .pr(px(UI_SPACING))
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(rgba(0x00000000))
        .when(selected, selected_surface)
        .hover(move |d| if selected { d } else { d.bg(rgb(HOVER)) })
}

fn queue_row_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    icon: impl IntoElement,
    trailing: Option<AnyElement>,
) -> BaseButton {
    let label = label.into();
    BaseButton::new(id)
        .h_full()
        .flex_1()
        .flex_shrink_1()
        .min_w_0()
        .px_2()
        .justify_start()
        .gap(px(6.))
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(rgba(0x00000000))
        .focus_visible(|d| d.border_color(rgb(FOCUS)))
        .styles(|styles| styles.disabled(|d| d.opacity(0.5)))
        .accessibility_label(label.clone())
        .child(icon)
        .child(div().flex_1().min_w_0().truncate().child(label))
        .when_some(trailing, |d, badge| d.child(badge))
}

fn working_tree_hover_card(
    item: &WorkingTreeQueueItem,
    default_base: Option<&str>,
    tip_branch: Option<&LocalBranchItem>,
) -> Div {
    let branch_label = if item.branch == "detached HEAD" || item.branch.is_empty() {
        format!("Detached {}", item.sha.get(..7).unwrap_or(&item.sha))
    } else {
        item.branch.clone()
    };

    let mut card = hover_card_surface().child(
        row()
            .gap(px(6.))
            .justify_between()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(TEXT))
                    .child("Working tree"),
            )
            .child(subtle_badge(
                branch_label,
                if item.dirty { BLUE } else { MUTED },
            )),
    );

    if item.dirty {
        let mut parts = Vec::new();
        if item.staged_files > 0 {
            parts.push((format!("{} staged", item.staged_files), SUCCESS));
        }
        if item.unstaged_files > 0 {
            parts.push((format!("{} unstaged", item.unstaged_files), WARNING));
        }
        if item.untracked_files > 0 {
            parts.push((format!("{} untracked", item.untracked_files), BLUE));
        }
        let mut summary = row().gap(px(6.)).flex_wrap();
        for (index, (text, color)) in parts.into_iter().enumerate() {
            if index > 0 {
                summary = summary.child(div().text_color(rgb(MUTED)).child("·"));
            }
            summary = summary.child(div().text_color(rgb(color)).child(text));
        }
        card = card.child(summary);
    } else {
        card = card.child(div().text_color(rgb(MUTED)).child("No uncommitted changes."));
    }

    if let Some(base) = default_base.filter(|base| !base.is_empty()) {
        card = card.child(
            div()
                .text_size(px(11.))
                .text_color(rgb(MUTED))
                .child(format!("Base: {}", short_ref_name(base))),
        );
    }

    if let Some(branch) = tip_branch
        && !branch.subject.is_empty()
    {
        let short_sha = branch.sha.get(..7).unwrap_or(&branch.sha);
        let age = format_relative_time(&branch.updated_at);
        card = card.child(
            column()
                .gap(px(2.))
                .pt(px(6.))
                .border_t_1()
                .border_color(rgb(BORDER))
                .child(div().text_color(rgb(TEXT)).child(branch.subject.clone()))
                .child(
                    row()
                        .gap(px(4.))
                        .text_size(px(11.))
                        .text_color(rgb(MUTED))
                        .child(short_sha.to_string())
                        .when(!branch.author.is_empty(), |d| {
                            d.child("·").child(branch.author.clone())
                        })
                        .when_some(age, |d, age| d.child("·").child(age)),
                ),
        );
    }

    card
}

fn pr_hover_card(pr: &PullRequestQueueItem) -> Div {
    let (status_label, status_color) = if pr.is_draft {
        ("Draft", MUTED)
    } else {
        ("Open", SUCCESS)
    };
    let (role_label, role_color) = match pr.role {
        PullRequestQueueRole::Authored => ("Mine", TEXT),
        PullRequestQueueRole::ReviewRequested => ("Review requested", BLUE),
        PullRequestQueueRole::Both => ("Mine · Review requested", BLUE),
    };
    let decision = match pr.review_decision.as_deref() {
        Some("APPROVED") => Some(("Approved", SUCCESS)),
        Some("CHANGES_REQUESTED") => Some(("Changes requested", DANGER)),
        Some("REVIEW_REQUIRED") => Some(("Review required", WARNING)),
        _ => None,
    };
    let age = format_relative_time(&pr.updated_at);

    let mut card = hover_card_surface()
        .child(
            row()
                .items_start()
                .gap(px(6.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(TEXT))
                        .child(pr.title.clone()),
                )
                .when(!pr.url.is_empty(), |d| {
                    let url = pr.url.clone();
                    d.child(
                        button(
                            SharedString::from(format!("queue-pr-open-{}", pr.number)),
                            "GitHub ↗",
                        )
                        .h(px(22.))
                        .px(px(7.))
                        .text_size(px(11.))
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                    )
                }),
        )
        .child(
            row()
                .gap(px(5.))
                .flex_wrap()
                .text_size(px(11.))
                .text_color(rgb(MUTED))
                .child(format!("#{}", pr.number))
                .when(!pr.author.is_empty(), |d| {
                    d.child("·").child(pr.author.clone())
                })
                .child("·")
                .child(div().text_color(rgb(status_color)).child(status_label))
                .when_some(age, |d, age| d.child("·").child(age)),
        )
        .child(
            row()
                .gap(px(5.))
                .flex_wrap()
                .child(subtle_badge(role_label, role_color))
                .when_some(decision, |d, (label, color)| {
                    d.child(subtle_badge(label, color))
                }),
        )
        .child(
            row()
                .gap(px(5.))
                .text_size(px(11.))
                .text_color(rgb(MUTED))
                .child(
                    Icon::new(IconName::GitBranch)
                        .size(px(12.))
                        .flex_shrink_0()
                        .text_color(rgb(MUTED)),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(format!("{} ← {}", pr.base_ref_name, pr.head_ref_name)),
                ),
        )
        .child(
            row()
                .gap(px(6.))
                .text_size(px(11.))
                .child(
                    div()
                        .text_color(rgb(MUTED))
                        .child(format!("{} files", pr.changed_files)),
                )
                .child(
                    div()
                        .text_color(rgb(SUCCESS))
                        .child(format!("+{}", pr.additions)),
                )
                .child(
                    div()
                        .text_color(rgb(DANGER))
                        .child(format!("−{}", pr.deletions)),
                ),
        );

    let body = pr.body.trim();
    if !body.is_empty() {
        let preview: String = if body.chars().count() > 280 {
            let truncated: String = body.chars().take(280).collect();
            format!("{}…", truncated.trim_end())
        } else {
            body.to_string()
        };
        card = card.child(
            div()
                .id(SharedString::from(format!("queue-pr-body-{}", pr.number)))
                .pt(px(6.))
                .border_t_1()
                .border_color(rgb(BORDER))
                .max_h(px(120.))
                .overflow_y_scroll()
                .text_size(px(11.))
                .text_color(rgb(MUTED))
                .child(
                    TextView::markdown(
                        SharedString::from(format!("queue-pr-md-{}", pr.number)),
                        preview,
                    )
                    .style(TextViewStyle::default().paragraph_gap(rems(0.25))),
                ),
        );
    }

    card
}

fn local_branch_hover_card(
    branch: &LocalBranchItem,
    default_base: &str,
    linked_pr: Option<&PullRequestQueueItem>,
) -> Div {
    let base_label = short_ref_name(default_base);
    let short_sha = branch.sha.get(..7).unwrap_or(&branch.sha);
    let age = format_relative_time(&branch.updated_at);

    let comparison = match (branch.ahead, branch.behind) {
        (0, 0) => format!("Up to date with {base_label}"),
        (ahead, 0) => format!(
            "{ahead} {} ahead of {base_label}",
            if ahead == 1 { "commit" } else { "commits" }
        ),
        (0, behind) => format!(
            "{behind} {} behind {base_label}",
            if behind == 1 { "commit" } else { "commits" }
        ),
        (ahead, behind) => format!("{ahead} ahead · {behind} behind {base_label}"),
    };

    let mut card = hover_card_surface()
        .child(
            row()
                .items_start()
                .gap(px(6.))
                .justify_between()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(TEXT))
                        .child(branch.name.clone()),
                )
                .when(branch.current, |d| d.child(subtle_badge("Checked out", BLUE))),
        )
        .child(div().text_size(px(11.)).text_color(rgb(MUTED)).child(comparison));

    if let Some(upstream) = &branch.upstream {
        card = card.child(
            div()
                .text_size(px(11.))
                .text_color(rgb(MUTED))
                .child(format!("Tracks {upstream}")),
        );
    }

    if let Some(pr) = linked_pr {
        let (status, color) = if pr.is_draft {
            ("Draft", MUTED)
        } else {
            ("Open", SUCCESS)
        };
        card = card.child(
            row()
                .gap(px(5.))
                .text_size(px(11.))
                .child(
                    Icon::new(if pr.is_draft {
                        IconName::GitPullRequestDraft
                    } else {
                        IconName::GitPullRequest
                    })
                    .size(px(12.))
                    .flex_shrink_0()
                    .text_color(rgb(color)),
                )
                .child(
                    div()
                        .text_color(rgb(TEXT))
                        .child(format!("PR #{}", pr.number)),
                )
                .child(div().text_color(rgb(color)).child(status))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(rgb(MUTED))
                        .child(pr.title.clone()),
                ),
        );
    }

    if !branch.subject.is_empty() {
        card = card.child(
            column()
                .gap(px(2.))
                .pt(px(6.))
                .border_t_1()
                .border_color(rgb(BORDER))
                .child(div().text_color(rgb(TEXT)).child(branch.subject.clone()))
                .child(
                    row()
                        .gap(px(4.))
                        .text_size(px(11.))
                        .text_color(rgb(MUTED))
                        .child(short_sha.to_string())
                        .when(!branch.author.is_empty(), |d| {
                            d.child("·").child(branch.author.clone())
                        })
                        .when_some(age, |d, age| d.child("·").child(age)),
                ),
        );
    }

    card
}

impl Rev {
    pub(super) fn ensure_queue_loaded(
        &mut self,
        repo: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.backend.is_none() || repo.is_empty() {
            return;
        }
        if !self.queue.local.contains_key(repo) && !self.queue.local_loading.contains(repo) {
            self.load_local_queue(repo.to_string(), window, cx);
        }
        if !self.queue.pull_requests.contains_key(repo)
            && !self.queue.pull_requests_loading.contains(repo)
        {
            self.load_pull_request_queue(repo.to_string(), window, cx);
        }
    }

    pub(super) fn refresh_queue(
        &mut self,
        repo: &str,
        include_pull_requests: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.backend.is_none() || repo.is_empty() {
            return;
        }
        self.load_local_queue(repo.to_string(), window, cx);
        if include_pull_requests {
            self.load_pull_request_queue(repo.to_string(), window, cx);
        }
    }

    pub(super) fn load_local_queue(
        &mut self,
        repo: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.backend.is_none() {
            return;
        }
        let epoch = {
            let entry = self.queue.local_epoch.entry(repo.clone()).or_insert(0);
            *entry += 1;
            *entry
        };
        self.queue.local_loading.insert(repo.clone());
        let target_repo = repo.clone();

        self.rpc_quiet(
            "localQueue",
            json!({ "repo": repo }),
            window,
            cx,
            move |this, result, _, cx| {
                if this.queue.local_epoch.get(&target_repo).copied() != Some(epoch) {
                    return;
                }
                this.queue.local_loading.remove(&target_repo);
                if let Ok(queue) = result.and_then(decode::<LocalQueue>) {
                    this.queue.local.insert(target_repo, queue);
                    cx.notify();
                }
            },
        );
    }

    pub(super) fn load_pull_request_queue(
        &mut self,
        repo: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.backend.is_none() {
            return;
        }
        let epoch = {
            let entry = self
                .queue
                .pull_requests_epoch
                .entry(repo.clone())
                .or_insert(0);
            *entry += 1;
            *entry
        };
        self.queue.pull_requests_loading.insert(repo.clone());
        let target_repo = repo.clone();
        cx.notify();

        self.rpc_quiet(
            "pullRequestQueue",
            json!({ "repo": repo }),
            window,
            cx,
            move |this, result, _, cx| {
                if this.queue.pull_requests_epoch.get(&target_repo).copied() != Some(epoch) {
                    return;
                }
                this.queue.pull_requests_loading.remove(&target_repo);
                match result.and_then(decode::<PullRequestQueue>) {
                    Ok(queue) => {
                        this.queue.pull_requests.insert(target_repo, queue);
                    }
                    Err(error) => {
                        this.queue.pull_requests.insert(
                            target_repo.clone(),
                            PullRequestQueue {
                                repo: target_repo,
                                items: Vec::new(),
                                unavailable_reason: Some(error),
                            },
                        );
                    }
                }
                cx.notify();
            },
        );
    }

    pub(super) fn forget_repo_queue(&mut self, repo: &str) {
        self.queue.local.remove(repo);
        self.queue.local_loading.remove(repo);
        self.queue.local_epoch.remove(repo);
        self.queue.pull_requests.remove(repo);
        self.queue.pull_requests_loading.remove(repo);
        self.queue.pull_requests_epoch.remove(repo);
        if self
            .queue
            .importing_pr
            .as_ref()
            .is_some_and(|(importing_repo, _)| importing_repo == repo)
        {
            self.queue.importing_pr = None;
        }
    }

    pub(super) fn close_repo_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.queue.repo_switcher_open {
            return;
        }
        self.queue.repo_switcher_open = false;
        if self
            .queue
            .repo_switcher_focus
            .contains_focused(window, cx)
        {
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    pub(super) fn switch_repo(
        &mut self,
        repo: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_repo_switcher(window, cx);
        self.queue
            .filter_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        let (request, file) = self
            .workspace
            .project_preferred_tab(&repo)
            .map(|tab| (tab.request.clone(), tab.file.clone()))
            .unwrap_or_else(|| (ReviewRequest::working_tree(repo.clone()), None));
        self.ensure_queue_loaded(&repo, window, cx);
        self.load_review(request, file, window, cx);
    }

    pub(super) fn open_queued_pr(
        &mut self,
        repo: String,
        pr: PullRequestQueueItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.loading
            || self.submitting
            || self.workspace_busy
            || self.queue.importing_pr.is_some()
        {
            return;
        }
        let pr_number = pr.number;
        let value = if pr.url.is_empty() {
            pr.number.to_string()
        } else {
            pr.url.clone()
        };
        self.error = None;
        self.queue.importing_pr = Some((repo.clone(), pr_number));
        let target_repo = repo.clone();
        cx.notify();

        self.rpc(
            "pr",
            json!({ "repo": repo, "value": value }),
            window,
            cx,
            move |this, result, window, cx| {
                if this.queue.importing_pr.as_ref() == Some(&(target_repo, pr_number)) {
                    this.queue.importing_pr = None;
                }
                if let Some(value) = this.result(result) {
                    match decode::<ReviewRequest>(value) {
                        Ok(request) => this.load_review(request, None, window, cx),
                        Err(error) => this.error = Some(error),
                    }
                }
            },
        );
    }

    pub(super) fn open_queued_branch(
        &mut self,
        repo: String,
        branch_ref: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let saved_file = self
            .workspace
            .project(&repo)
            .and_then(|project| {
                project.tabs.iter().find(|tab| {
                    tab.kind == TabKind::Branch
                        && tab.request.head.as_deref() == Some(branch_ref.as_str())
                })
            })
            .and_then(|tab| tab.file.clone());

        self.load_review(
            ReviewRequest {
                repo,
                head: Some(branch_ref),
                mode: Some("branch".into()),
                ..Default::default()
            },
            saved_file,
            window,
            cx,
        );
    }

    fn is_working_tree_active(&self, repo: &str) -> bool {
        if let Some(tab) = self.workspace.active_tab() {
            return tab.kind == TabKind::Current && tab.request.repo == repo;
        }
        self.review.as_ref().is_some_and(|review| {
            review.request.repo == repo && review.request.mode.as_deref() == Some("working")
        })
    }

    fn is_pr_active(&self, repo: &str, pr_number: usize) -> bool {
        if let Some(tab) = self.workspace.active_tab()
            && tab.request.repo == repo
            && tab.kind == TabKind::Pr
            && tab
                .request
                .head
                .as_deref()
                .and_then(extract_pr_number)
                .and_then(|n| n.parse::<usize>().ok())
                == Some(pr_number)
        {
            return true;
        }
        self.review.as_ref().is_some_and(|review| {
            review.request.repo == repo
                && review.request.mode.as_deref() != Some("working")
                && review
                    .pull_request
                    .as_ref()
                    .is_some_and(|pr| pr.number == pr_number)
                && review
                    .request
                    .head
                    .as_deref()
                    .is_some_and(|head| head.starts_with("refs/rev/"))
        })
    }

    fn is_branch_active(&self, repo: &str, branch: &LocalBranchItem) -> bool {
        let head = self
            .workspace
            .active_tab()
            .filter(|tab| tab.request.repo == repo && tab.kind == TabKind::Branch)
            .and_then(|tab| tab.request.head.as_deref())
            .or_else(|| {
                self.review
                    .as_ref()
                    .filter(|review| {
                        review.request.repo == repo
                            && review.request.mode.as_deref() == Some("branch")
                    })
                    .and_then(|review| review.request.head.as_deref())
            });
        head.is_some_and(|head| head == branch.ref_name || head == branch.name)
    }

    fn render_repo_switcher(
        &self,
        active_project: Option<&Project>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.queue.repo_switcher_open;
        let animated = AnimatedPopover::new("repo-switcher-popover", open, window, cx);
        let active_repo = active_project.map(|p| p.repo.clone());

        let content = animated.visible().then(|| {
            let mut list = column().gap(px(2.));
            for project in &self.workspace.projects {
                let repo = project.repo.clone();
                let switch_repo = repo.clone();
                let remove_repo = repo.clone();
                let is_active = active_repo.as_deref() == Some(repo.as_str());
                let hover_group = SharedString::from(format!("switcher-repo-{repo}"));
                let branch_subtitle = self
                    .queue
                    .local
                    .get(&repo)
                    .map(|q| q.working_tree.branch.clone())
                    .or_else(|| {
                        project
                            .tabs
                            .iter()
                            .find(|tab| tab.kind == TabKind::Current)
                            .and_then(|tab| {
                                tab.label
                                    .strip_prefix("Working tree · ")
                                    .map(str::to_owned)
                            })
                    });

                list = list.child(
                    row()
                        .id(hover_group.clone())
                        .group(hover_group.clone())
                        .w_full()
                        .min_w_0()
                        .h(px(36.))
                        .gap(px(UI_SPACING))
                        .pr(px(UI_SPACING))
                        .rounded(px(CONTROL_RADIUS))
                        .border_1()
                        .border_color(rgba(0x00000000))
                        .when(is_active, selected_surface)
                        .hover(move |d| if is_active { d } else { d.bg(rgb(HOVER)) })
                        .child(
                            BaseButton::new(SharedString::from(format!("switch-to-{repo}")))
                                .h_full()
                                .flex_1()
                                .min_w_0()
                                .px_2()
                                .justify_start()
                                .gap(px(6.))
                                .rounded(px(CONTROL_RADIUS))
                                .accessibility_label(format!("Switch to {}", project.name))
                                .child(
                                    Icon::new(IconName::FolderGit2)
                                        .size(px(14.))
                                        .flex_shrink_0()
                                        .text_color(rgb(MUTED)),
                                )
                                .child(
                                    column()
                                        .flex_1()
                                        .min_w_0()
                                        .gap_0()
                                        .line_height(px(14.))
                                        .child(
                                            div()
                                                .truncate()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_size(px(12.))
                                                .child(project.name.clone()),
                                        )
                                        .when_some(branch_subtitle, |d, branch| {
                                            d.child(
                                                div()
                                                    .truncate()
                                                    .text_size(px(10.))
                                                    .text_color(rgb(MUTED))
                                                    .child(branch),
                                            )
                                        }),
                                )
                                .when(is_active, |d| {
                                    d.child(
                                        Icon::new(IconName::Check)
                                            .size(px(12.))
                                            .flex_shrink_0()
                                            .text_color(rgb(MUTED)),
                                    )
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.switch_repo(switch_repo.clone(), window, cx);
                                })),
                        )
                        .child(
                            icon_button(
                                SharedString::from(format!("remove-{repo}")),
                                format!("Remove {} from sidebar", project.name),
                                IconName::Close,
                            )
                            .invisible()
                            .group_hover(hover_group, |d| d.visible())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.close_repo_switcher(window, cx);
                                this.workspace_action(
                                    json!({ "type": "removeProject", "repo": remove_repo }),
                                    is_active,
                                    window,
                                    cx,
                                );
                            })),
                        ),
                );
            }

            popover_surface()
                .id("repo-switcher-menu")
                .debug_selector(|| "repo-switcher-menu".into())
                .w(px(SIDEBAR_WIDTH - UI_SPACING * 2.))
                .p(px(UI_SPACING))
                .gap(px(UI_SPACING))
                .child(
                    div()
                        .px(px(6.))
                        .pt(px(2.))
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(MUTED))
                        .child("Repositories"),
                )
                .child(
                    div()
                        .id("repo-switcher-list")
                        .max_h(px(240.))
                        .overflow_y_scroll()
                        .child(list),
                )
                .child(
                    div()
                        .pt(px(UI_SPACING))
                        .border_t_1()
                        .border_color(rgb(BORDER))
                        .child(
                            BaseButton::new("switcher-open-repo")
                                .w_full()
                                .h(px(LIST_ROW_HEIGHT))
                                .px_2()
                                .justify_start()
                                .gap(px(6.))
                                .rounded(px(CONTROL_RADIUS))
                                .text_size(px(12.))
                                .text_color(rgb(TEXT))
                                .hover(|d| d.bg(rgb(HOVER)))
                                .child(
                                    Icon::new(IconName::FolderPlus)
                                        .size(px(14.))
                                        .flex_shrink_0()
                                        .text_color(rgb(MUTED)),
                                )
                                .child("Open repository…")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.close_repo_switcher(window, cx);
                                    this.pick_folder(window, cx);
                                })),
                        ),
                )
        });

        let trigger_label = active_project
            .map(|p| p.name.clone())
            .unwrap_or_else(|| "Open repository…".into());
        let has_projects = !self.workspace.projects.is_empty();
        let this = cx.entity().downgrade();

        let trigger = BaseButton::new("repo-switcher-trigger")
            .debug_selector(|| "repo-switcher-trigger".into())
            .flex_1()
            .min_w_0()
            .h(px(26.))
            .px(px(8.))
            .justify_start()
            .gap(px(6.))
            .rounded(px(CONTROL_RADIUS))
            .bg(rgb(SURFACE))
            .border_1()
            .border_color(rgb(if open { SELECTED_BORDER } else { BORDER }))
            .hover(|d| d.bg(rgb(HOVER)).border_color(rgb(CONTROL_BORDER)))
            .focus_visible(|d| d.border_color(rgb(FOCUS)))
            .accessibility_label(format!("Repository: {trigger_label}"))
            .child(
                Icon::new(IconName::FolderGit2)
                    .size(px(14.))
                    .flex_shrink_0()
                    .text_color(rgb(MUTED)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(12.))
                    .child(trigger_label),
            )
            .when(has_projects, |d| {
                d.child(
                    Icon::new(IconName::ChevronsUpDown)
                        .size(px(12.))
                        .flex_shrink_0()
                        .text_color(rgb(MUTED)),
                )
            });

        if !has_projects {
            return trigger
                .on_click(cx.listener(|this, _, window, cx| this.pick_folder(window, cx)))
                .into_any_element();
        }

        let popover = Popover::new("repo-switcher-popover")
            .flex_1()
            .min_w_0()
            .track_focus(&self.queue.repo_switcher_focus)
            .on_open_change(move |is_open, window, cx| {
                _ = this.update(cx, |this, cx| {
                    if *is_open {
                        if this.branch_popover.is_open() {
                            this.close_branch_popover(window, cx);
                        }
                        this.queue.repo_switcher_open = true;
                        cx.notify();
                    } else {
                        this.close_repo_switcher(window, cx);
                    }
                });
            })
            .trigger(trigger);

        animated.render(popover, content)
    }

    fn section_header(
        &self,
        id: &'static str,
        title: &'static str,
        count: Option<usize>,
        collapsed: bool,
        on_toggle: impl Fn(&mut Self, &ClickEvent, &mut Window, &mut Context<Self>) + 'static,
        trailing: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> Div {
        row()
            .w_full()
            .min_w_0()
            .h(px(24.))
            .gap(px(2.))
            .pr(px(2.))
            .child(
                BaseButton::new(id)
                    .debug_selector(move || id.to_string())
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .px(px(4.))
                    .justify_start()
                    .gap(px(4.))
                    .rounded(px(CONTROL_RADIUS))
                    .hover(|d| d.bg(rgb(HOVER)))
                    .aria_expanded(!collapsed)
                    .child(
                        Icon::new(if collapsed {
                            IconName::ChevronRight
                        } else {
                            IconName::ChevronDown
                        })
                        .size(px(12.))
                        .flex_shrink_0()
                        .text_color(rgb(MUTED)),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(MUTED))
                            .child(title),
                    )
                    .when_some(count, |d, count| {
                        d.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(MUTED))
                                .child(count.to_string()),
                        )
                    })
                    .on_click(cx.listener(on_toggle)),
            )
            .when_some(trailing, |d, el| d.child(el))
    }

    pub(super) fn sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let active_project = self.workspace.active_project().cloned();
        let hover_suppressed = self.queue.repo_switcher_open
            || self.branch_popover.is_open()
            || self.command_palette_open
            || self.commit_picker.open;

        let header = row()
            .h(px(ICON_BUTTON_SIZE + UI_SPACING * 2. + 2.))
            .flex_shrink_0()
            .px(px(UI_SPACING))
            .gap(px(UI_SPACING))
            .child(self.render_repo_switcher(active_project.as_ref(), window, cx))
            .when_some(active_project.as_ref(), |d, project| {
                d.child(self.render_branch_popover(&project.repo, &project.name, window, cx))
            })
            .when(active_project.is_none(), |d| {
                d.child(
                    icon_button("add-project", "Open repository", IconName::Plus)
                        .on_click(cx.listener(|this, _, window, cx| this.pick_folder(window, cx))),
                )
            });

        let body = if let Some(project) = active_project {
            let repo = project.repo.clone();
            let query = self.queue.filter_query(cx);
            let local = self.queue.local.get(&repo).cloned();
            let local_loading = self.queue.local_loading.contains(&repo);
            let prs = self.queue.pull_requests.get(&repo).cloned();
            let prs_loading = self.queue.pull_requests_loading.contains(&repo);

            let mut sections = column().gap(px(10.));

            // 1. Working tree section (current checkout).
            let current_tab = project.tabs.iter().find(|t| t.kind == TabKind::Current);
            let working_item = local.as_ref().map(|q| q.working_tree.clone()).unwrap_or_else(|| {
                let branch = current_tab
                    .and_then(|t| t.label.strip_prefix("Working tree · "))
                    .unwrap_or("Working tree")
                    .to_string();
                WorkingTreeQueueItem {
                    branch,
                    sha: current_tab
                        .and_then(|t| t.head_sha.clone())
                        .unwrap_or_default(),
                    ..Default::default()
                }
            });
            let working_matches = matches_filter(
                &query,
                &["working tree", &working_item.branch],
            );
            if working_matches {
                let wt_active = self.is_working_tree_active(&repo);
                let wt_request = current_tab
                    .map(|t| t.request.clone())
                    .unwrap_or_else(|| ReviewRequest::working_tree(repo.clone()));
                let wt_file = current_tab.and_then(|t| t.file.clone());
                let wt_label = if working_item.branch == "detached HEAD"
                    || working_item.branch.is_empty()
                {
                    format!(
                        "Detached {}",
                        working_item.sha.get(..7).unwrap_or(&working_item.sha)
                    )
                } else {
                    working_item.branch.clone()
                };
                let wt_trailing = if working_item.dirty {
                    Some(
                        div()
                            .px(px(5.))
                            .py(px(1.))
                            .rounded(px(4.))
                            .bg(rgb(SURFACE))
                            .border_1()
                            .border_color(rgb(BORDER))
                            .text_size(px(10.))
                            .line_height(px(12.))
                            .text_color(rgb(BLUE))
                            .flex_shrink_0()
                            .child(format!("{}", working_item.changed_files))
                            .into_any_element(),
                    )
                } else if local.is_some() {
                    Some(
                        div()
                            .text_size(px(10.))
                            .text_color(rgb(MUTED))
                            .flex_shrink_0()
                            .child("clean")
                            .into_any_element(),
                    )
                } else {
                    None
                };
                let wt_default_base = local.as_ref().map(|q| q.default_base.clone());
                let wt_tip_branch = local
                    .as_ref()
                    .and_then(|q| q.branches.iter().find(|b| b.current).cloned());
                let wt_hover_item = working_item.clone();

                let wt_row = QueueHoverCard::new(
                    format!("queue-wt-{repo}"),
                    hover_suppressed,
                    queue_row("queue-working-tree-row", wt_active)
                        .debug_selector(|| "queue-working-tree-row".into())
                        .child(
                            queue_row_button(
                                "queue-working-tree",
                                wt_label,
                                Icon::new(IconName::MonitorDot)
                                    .size(px(14.))
                                    .flex_shrink_0()
                                    .text_color(rgb(if working_item.dirty { BLUE } else { MUTED })),
                                wt_trailing,
                            )
                            .aria_selected(wt_active)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.load_review(wt_request.clone(), wt_file.clone(), window, cx);
                            })),
                        ),
                    move |_, _| {
                        working_tree_hover_card(
                            &wt_hover_item,
                            wt_default_base.as_deref(),
                            wt_tip_branch.as_ref(),
                        )
                    },
                );

                sections = sections.child(
                    column()
                        .gap(px(2.))
                        .child(
                            div()
                                .px(px(6.))
                                .h(px(20.))
                                .flex()
                                .items_center()
                                .text_size(px(11.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(MUTED))
                                .child("Working tree"),
                        )
                        .child(wt_row),
                );
            }

            // 2. Pull requests section (authored by me + review requested).
            let pr_items: Vec<PullRequestQueueItem> = prs
                .as_ref()
                .map(|queue| {
                    queue
                        .items
                        .iter()
                        .filter(|pr| {
                            let number_tag = format!("#{}", pr.number);
                            let role_text = match pr.role {
                                PullRequestQueueRole::Authored => "mine authored",
                                PullRequestQueueRole::ReviewRequested => "review requested",
                                PullRequestQueueRole::Both => "mine review requested",
                            };
                            matches_filter(
                                &query,
                                &[
                                    &pr.title,
                                    &number_tag,
                                    &pr.author,
                                    &pr.head_ref_name,
                                    &pr.base_ref_name,
                                    role_text,
                                    if pr.is_draft { "draft" } else { "open" },
                                ],
                            )
                        })
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            let pr_refresh_repo = repo.clone();
            let pr_count = prs.as_ref().map(|_| pr_items.len());
            let mut pr_section = column().gap(px(2.)).child(self.section_header(
                "section-pull-requests",
                "Pull requests",
                pr_count,
                self.queue.prs_collapsed,
                |this, _, _, cx| {
                    this.queue.prs_collapsed = !this.queue.prs_collapsed;
                    cx.notify();
                },
                Some(
                    icon_button(
                        "refresh-pr-queue",
                        "Refresh pull requests",
                        IconName::RefreshCw,
                    )
                    .size(px(20.))
                    .disabled(prs_loading)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.load_pull_request_queue(pr_refresh_repo.clone(), window, cx);
                    }))
                    .into_any_element(),
                ),
                cx,
            ));

            if !self.queue.prs_collapsed {
                if prs_loading && prs.is_none() {
                    pr_section = pr_section.child(
                        div()
                            .px(px(8.))
                            .py(px(4.))
                            .text_size(px(11.))
                            .text_color(rgb(MUTED))
                            .child("Loading pull requests…"),
                    );
                } else if let Some(reason) = prs
                    .as_ref()
                    .and_then(|queue| queue.unavailable_reason.as_ref())
                    .filter(|_| pr_items.is_empty())
                {
                    pr_section = pr_section.child(
                        div()
                            .px(px(8.))
                            .py(px(4.))
                            .text_size(px(11.))
                            .text_color(rgb(MUTED))
                            .whitespace_normal()
                            .child(reason.clone()),
                    );
                } else if pr_items.is_empty() {
                    pr_section = pr_section.child(
                        div()
                            .px(px(8.))
                            .py(px(4.))
                            .text_size(px(11.))
                            .text_color(rgb(MUTED))
                            .child(if query.is_empty() {
                                "No open PRs in your queue."
                            } else {
                                "No matching pull requests."
                            }),
                    );
                } else {
                    for pr in pr_items {
                        let pr_active = self.is_pr_active(&repo, pr.number);
                        let importing =
                            self.queue.importing_pr.as_ref() == Some(&(repo.clone(), pr.number));
                        let (icon_name, icon_color) = if pr.is_draft {
                            (IconName::GitPullRequestDraft, MUTED)
                        } else if pr.role == PullRequestQueueRole::ReviewRequested {
                            (IconName::GitPullRequestArrow, BLUE)
                        } else {
                            (IconName::GitPullRequest, SUCCESS)
                        };
                        let trailing = row()
                            .gap(px(4.))
                            .flex_shrink_0()
                            .when(
                                pr.role == PullRequestQueueRole::ReviewRequested && !importing,
                                |d| {
                                    d.child(
                                        div()
                                            .size(px(6.))
                                            .rounded_full()
                                            .bg(rgb(BLUE))
                                            .flex_shrink_0(),
                                    )
                                },
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(MUTED))
                                    .child(if importing {
                                        "…".to_string()
                                    } else {
                                        format!("#{}", pr.number)
                                    }),
                            )
                            .into_any_element();

                        let click_repo = repo.clone();
                        let click_pr = pr.clone();
                        let hover_pr = pr.clone();
                        let pr_number = pr.number;
                        let row_id = SharedString::from(format!("queue-pr-row-{pr_number}"));

                        pr_section = pr_section.child(QueueHoverCard::new(
                            format!("queue-pr-{repo}-{pr_number}"),
                            hover_suppressed,
                            queue_row(row_id.clone(), pr_active)
                                .debug_selector(move || row_id.to_string())
                                .child(
                                    queue_row_button(
                                        SharedString::from(format!("queue-pr-btn-{pr_number}")),
                                        pr.title.clone(),
                                        Icon::new(icon_name)
                                            .size(px(14.))
                                            .flex_shrink_0()
                                            .text_color(rgb(icon_color)),
                                        Some(trailing),
                                    )
                                    .disabled(importing)
                                    .aria_selected(pr_active)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_queued_pr(
                                            click_repo.clone(),
                                            click_pr.clone(),
                                            window,
                                            cx,
                                        );
                                    })),
                                ),
                            move |_, _| pr_hover_card(&hover_pr),
                        ));
                    }
                }
            }
            sections = sections.child(pr_section);

            // 3. Local branches section.
            let default_base = local
                .as_ref()
                .map(|q| q.default_base.clone())
                .unwrap_or_else(|| "main".into());
            let branch_items: Vec<LocalBranchItem> = local
                .as_ref()
                .map(|queue| {
                    visible_local_branches(queue)
                        .into_iter()
                        .filter(|branch| {
                            matches_filter(
                                &query,
                                &[&branch.name, &branch.subject, &branch.author],
                            )
                        })
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            let branch_count = local.as_ref().map(|_| branch_items.len());
            let mut branch_section = column().gap(px(2.)).child(self.section_header(
                "section-local-branches",
                "Local branches",
                branch_count,
                self.queue.branches_collapsed,
                |this, _, _, cx| {
                    this.queue.branches_collapsed = !this.queue.branches_collapsed;
                    cx.notify();
                },
                None,
                cx,
            ));

            if !self.queue.branches_collapsed {
                if local_loading && local.is_none() {
                    branch_section = branch_section.child(
                        div()
                            .px(px(8.))
                            .py(px(4.))
                            .text_size(px(11.))
                            .text_color(rgb(MUTED))
                            .child("Loading branches…"),
                    );
                } else if branch_items.is_empty() {
                    branch_section = branch_section.child(
                        div()
                            .px(px(8.))
                            .py(px(4.))
                            .text_size(px(11.))
                            .text_color(rgb(MUTED))
                            .child(if query.is_empty() {
                                "No local branches ahead of base."
                            } else {
                                "No matching branches."
                            }),
                    );
                } else {
                    for (index, branch) in branch_items.into_iter().enumerate() {
                        let branch_active = self.is_branch_active(&repo, &branch);
                        let linked_pr = prs
                            .as_ref()
                            .and_then(|q| {
                                q.items
                                    .iter()
                                    .find(|pr| pr.head_ref_name == branch.name)
                            })
                            .cloned();

                        let trailing = if branch.ahead > 0 || linked_pr.is_some() {
                            Some(
                                row()
                                    .gap(px(4.))
                                    .flex_shrink_0()
                                    .when_some(linked_pr.as_ref(), |d, pr| {
                                        d.child(
                                            div()
                                                .text_size(px(10.))
                                                .text_color(rgb(MUTED))
                                                .child(format!("#{}", pr.number)),
                                        )
                                    })
                                    .when(branch.ahead > 0, |d| {
                                        d.child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(rgb(MUTED))
                                                .child(format!("+{}", branch.ahead)),
                                        )
                                    })
                                    .into_any_element(),
                            )
                        } else {
                            None
                        };

                        let click_repo = repo.clone();
                        let click_ref = branch.ref_name.clone();
                        let hover_branch = branch.clone();
                        let hover_base = default_base.clone();
                        let row_id = SharedString::from(format!("queue-branch-row-{index}"));

                        branch_section = branch_section.child(QueueHoverCard::new(
                            format!("queue-branch-{repo}-{}", branch.name),
                            hover_suppressed,
                            queue_row(row_id.clone(), branch_active)
                                .debug_selector(move || row_id.to_string())
                                .child(
                                    queue_row_button(
                                        SharedString::from(format!("queue-branch-btn-{index}")),
                                        branch.name.clone(),
                                        Icon::new(IconName::GitBranch)
                                            .size(px(14.))
                                            .flex_shrink_0()
                                            .text_color(rgb(if branch.current {
                                                TEXT
                                            } else {
                                                MUTED
                                            })),
                                        trailing,
                                    )
                                    .aria_selected(branch_active)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_queued_branch(
                                            click_repo.clone(),
                                            click_ref.clone(),
                                            window,
                                            cx,
                                        );
                                    })),
                                ),
                            move |_, _| {
                                local_branch_hover_card(
                                    &hover_branch,
                                    &hover_base,
                                    linked_pr.as_ref(),
                                )
                            },
                        ));
                    }
                }
            }
            sections = sections.child(branch_section);

            // 4. Custom comparisons (manually opened diffs or PRs outside the queue).
            let custom: Vec<ReviewTab> = custom_tabs(&project, local.as_ref(), prs.as_ref())
                .into_iter()
                .filter(|tab| matches_filter(&query, &[&tab.label]))
                .cloned()
                .collect();
            if !custom.is_empty() {
                let mut custom_section = column().gap(px(2.)).child(self.section_header(
                    "section-custom",
                    "Custom",
                    Some(custom.len()),
                    self.queue.custom_collapsed,
                    |this, _, _, cx| {
                        this.queue.custom_collapsed = !this.queue.custom_collapsed;
                        cx.notify();
                    },
                    None,
                    cx,
                ));
                if !self.queue.custom_collapsed {
                    for tab in custom {
                        let id = tab.id.clone();
                        let close = id.clone();
                        let active = self.workspace.active_tab_id.as_ref() == Some(&tab.id);
                        let request = tab.request.clone();
                        let file = tab.file.clone();
                        let hover_group = SharedString::from(format!("review-row-{id}"));
                        let icon = if tab.kind == TabKind::Pr {
                            IconName::GitPullRequest
                        } else {
                            IconName::GitCompare
                        };

                        custom_section = custom_section.child(
                            queue_row(hover_group.clone(), active)
                                .group(hover_group.clone())
                                .child(
                                    queue_row_button(
                                        SharedString::from(format!("tab-{id}")),
                                        tab.label.clone(),
                                        Icon::new(icon)
                                            .size(px(14.))
                                            .flex_shrink_0()
                                            .text_color(rgb(MUTED)),
                                        None,
                                    )
                                    .aria_selected(active)
                                    .on_click(cx.listener(
                                        move |this, _, window, cx| {
                                            this.load_review(
                                                request.clone(),
                                                file.clone(),
                                                window,
                                                cx,
                                            )
                                        },
                                    )),
                                )
                                .child(
                                    icon_button(
                                        SharedString::from(format!("close-{id}")),
                                        format!("Close {}", tab.label),
                                        IconName::Close,
                                    )
                                    .invisible()
                                    .group_hover(hover_group, |button| button.visible())
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.workspace_action(
                                            json!({ "type": "closeTab", "id": close }),
                                            active,
                                            window,
                                            cx,
                                        )
                                    })),
                                ),
                        );
                    }
                }
                sections = sections.child(custom_section);
            }

            let filter_bar = row()
                .flex_shrink_0()
                .px(px(UI_SPACING))
                .pb(px(UI_SPACING))
                .child(
                    row()
                        .debug_selector(|| "queue-filter-bar".into())
                        .flex_1()
                        .min_w_0()
                        .h(px(26.))
                        .px(px(7.))
                        .gap(px(5.))
                        .rounded(px(CONTROL_RADIUS))
                        .bg(rgb(BG))
                        .border_1()
                        .border_color(rgb(BORDER))
                        .child(
                            Icon::new(IconName::Search)
                                .size(px(12.))
                                .flex_shrink_0()
                                .text_color(rgb(MUTED)),
                        )
                        .child(
                            Input::new(&self.queue.filter_input)
                                .id("queue-filter-input")
                                .small()
                                .appearance(false)
                                .h(px(22.))
                                .flex_1()
                                .min_w_0()
                                .text_size(px(12.))
                                .aria_label("Filter pull requests and branches"),
                        )
                        .when(!query.is_empty(), |d| {
                            d.child(
                                icon_button("clear-queue-filter", "Clear filter", IconName::Close)
                                    .size(px(18.))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.queue.filter_input.update(cx, |input, cx| {
                                            input.set_value("", window, cx)
                                        });
                                        cx.notify();
                                    })),
                            )
                        }),
                );

            column()
                .flex_1()
                .min_h_0()
                .child(filter_bar)
                .child(
                    div()
                        .id("review-queue-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .px(px(UI_SPACING))
                        .pb(px(UI_SPACING * 2.))
                        .child(sections),
                )
                .into_any_element()
        } else {
            column()
                .flex_1()
                .px(px(12.))
                .py(px(16.))
                .gap(px(6.))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(MUTED))
                        .whitespace_normal()
                        .child("Open a repository to see its pull requests and local branches."),
                )
                .into_any_element()
        };

        column()
            .id("project-sidebar")
            .track_focus(&self.sidebar_focus)
            .w(px(SIDEBAR_WIDTH))
            .h_full()
            .flex_shrink_0()
            .bg(rgb(PANEL))
            .border_r_1()
            .border_color(rgb(BORDER))
            .child(header)
            .child(body)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        LocalBranchItem, LocalQueue, format_relative_time_from, matches_filter,
        parse_iso8601_unix_secs, visible_local_branches,
    };

    #[test]
    fn filter_matches_multi_token_case_insensitively() {
        assert!(matches_filter("", &["anything"]));
        assert!(matches_filter("  ", &["anything"]));
        assert!(matches_filter("fix #42", &["Fix sidebar", "#42"]));
        assert!(matches_filter("ALICE draft", &["alice", "draft"]));
        assert!(!matches_filter("alice open", &["alice", "draft"]));
    }

    #[test]
    fn relative_time_parses_iso_timestamps_with_utc_and_offsets() {
        let now = parse_iso8601_unix_secs("2026-06-15T12:00:00Z").unwrap();
        assert_eq!(
            format_relative_time_from("2026-06-15T11:59:30Z", now).as_deref(),
            Some("just now")
        );
        assert_eq!(
            format_relative_time_from("2026-06-15T11:45:00Z", now).as_deref(),
            Some("15m ago")
        );
        assert_eq!(
            format_relative_time_from("2026-06-15T09:00:00Z", now).as_deref(),
            Some("3h ago")
        );
        assert_eq!(
            format_relative_time_from("2026-06-12T12:00:00Z", now).as_deref(),
            Some("3d ago")
        );
        assert_eq!(
            format_relative_time_from("2026-06-15T07:00:00-05:00", now).as_deref(),
            Some("just now")
        );
        assert_eq!(format_relative_time_from("not-a-date", now), None);
    }

    #[test]
    fn default_branch_with_no_commits_ahead_is_hidden_from_local_branches() {
        let queue = LocalQueue {
            repo: "/repo".into(),
            default_base: "origin/main".into(),
            working_tree: Default::default(),
            branches: vec![
                LocalBranchItem {
                    name: "main".into(),
                    is_default: true,
                    ahead: 0,
                    ..Default::default()
                },
                LocalBranchItem {
                    name: "agent/task".into(),
                    is_default: false,
                    ahead: 2,
                    ..Default::default()
                },
            ],
        };
        let names: Vec<_> = visible_local_branches(&queue)
            .into_iter()
            .map(|b| b.name.as_str())
            .collect();
        assert_eq!(names, vec!["agent/task"]);
    }
}
