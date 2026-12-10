use super::controls::*;
use super::settings_modal::section_heading;
use super::tooltip::TooltipExt as _;
use super::*;
use crate::theme::*;
use gpui_kit::{assets::IconName, component::Icon};
use serde::Deserialize;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum ConnectionState {
    Ready,
    SignedOut,
    Missing,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum ConnectionSource {
    Managed,
    Homebrew,
    System,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ConnectionStatus {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) description: String,
    pub(super) state: ConnectionState,
    #[serde(default)]
    pub(super) source: Option<ConnectionSource>,
    #[serde(default)]
    pub(super) version: Option<String>,
    #[serde(default)]
    pub(super) latest_version: Option<String>,
    #[serde(default)]
    pub(super) update_available: bool,
    #[serde(default)]
    pub(super) can_install: bool,
    #[serde(default)]
    pub(super) can_update: bool,
    #[serde(default)]
    pub(super) can_sign_in: bool,
    #[serde(default)]
    pub(super) account: Option<String>,
    #[serde(default)]
    pub(super) detail: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ConnectionAction {
    Installing,
    Updating,
    StartingSignIn,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ConnectionSignInSession {
    pub(super) session_id: String,
    pub(super) id: String,
    pub(super) code: String,
    pub(super) url: String,
}

impl ConnectionStatus {
    fn badge(&self) -> (&'static str, u32) {
        match self.state {
            ConnectionState::Ready => ("Connected", palette().success),
            ConnectionState::SignedOut => ("Signed out", palette().warning),
            ConnectionState::Missing => ("Not installed", palette().muted),
            ConnectionState::Error => ("Error", palette().danger),
        }
    }

    fn summary(&self) -> String {
        let mut parts = Vec::new();
        if let Some(version) = &self.version {
            parts.push(format!("v{version}"));
        }
        match self.state {
            ConnectionState::Ready => {
                if let Some(account) = &self.account {
                    parts.push(format!("Signed in as {account}"));
                }
            }
            ConnectionState::SignedOut => parts.push("Not signed in".into()),
            ConnectionState::Missing => parts.push("Not installed".into()),
            ConnectionState::Error => {}
        }
        if self.update_available
            && let Some(latest) = &self.latest_version
        {
            parts.push(format!("v{latest} available"));
        }
        let show_detail = match self.state {
            ConnectionState::Missing => !self.can_install,
            ConnectionState::SignedOut => !self.can_sign_in,
            ConnectionState::Ready | ConnectionState::Error => true,
        };
        if show_detail && let Some(detail) = &self.detail {
            parts.push(detail.clone());
        }
        parts.join(" · ")
    }
}

#[derive(Default)]
pub(super) struct Connections {
    pub(super) checking: bool,
    pub(super) statuses: Option<Result<Vec<ConnectionStatus>, String>>,
    pub(super) busy: HashMap<String, ConnectionAction>,
    pub(super) errors: HashMap<String, String>,
    pub(super) sign_in: Option<ConnectionSignInSession>,
}

impl Sift {
    pub(super) fn check_connections(
        &mut self,
        refresh: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.connections.checking {
            return;
        }
        self.connections.checking = true;
        cx.notify();
        self.rpc_quiet(
            "connections",
            json!({ "refresh": refresh }),
            window,
            cx,
            |this, result, _, cx| {
                this.connections.checking = false;
                this.connections.statuses = Some(result.and_then(decode::<Vec<ConnectionStatus>>));
                cx.notify();
            },
        );
    }

    pub(super) fn install_connection(
        &mut self,
        id: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.connections.busy.contains_key(&id) {
            return;
        }
        self.connections
            .busy
            .insert(id.clone(), ConnectionAction::Installing);
        self.connections.errors.remove(&id);
        cx.notify();
        let key = id.clone();
        self.rpc_quiet(
            "connectionInstall",
            json!({ "id": id }),
            window,
            cx,
            move |this, result, _, cx| {
                this.connections.busy.remove(&key);
                match result.and_then(decode::<Vec<ConnectionStatus>>) {
                    Ok(statuses) => {
                        this.connections.errors.remove(&key);
                        this.connections.statuses = Some(Ok(statuses));
                    }
                    Err(error) => {
                        this.connections.errors.insert(key, error);
                    }
                }
                cx.notify();
            },
        );
    }

    pub(super) fn update_connection(
        &mut self,
        id: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.connections.busy.contains_key(&id) {
            return;
        }
        self.connections
            .busy
            .insert(id.clone(), ConnectionAction::Updating);
        self.connections.errors.remove(&id);
        cx.notify();
        let key = id.clone();
        self.rpc_quiet(
            "connectionUpdate",
            json!({ "id": id }),
            window,
            cx,
            move |this, result, _, cx| {
                this.connections.busy.remove(&key);
                match result.and_then(decode::<Vec<ConnectionStatus>>) {
                    Ok(statuses) => {
                        this.connections.errors.remove(&key);
                        this.connections.statuses = Some(Ok(statuses));
                    }
                    Err(error) => {
                        this.connections.errors.insert(key, error);
                    }
                }
                cx.notify();
            },
        );
    }

    pub(super) fn start_connection_sign_in(
        &mut self,
        id: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.connections.busy.contains_key(&id) {
            return;
        }
        self.connections
            .busy
            .insert(id.clone(), ConnectionAction::StartingSignIn);
        self.connections.errors.remove(&id);
        cx.notify();
        let key = id.clone();
        self.rpc_quiet(
            "connectionSignInStart",
            json!({ "id": id }),
            window,
            cx,
            move |this, result, window, cx| {
                this.connections.busy.remove(&key);
                match result.and_then(decode::<ConnectionSignInSession>) {
                    Ok(session) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(session.code.clone()));
                        cx.open_url(&session.url);
                        let session_id = session.session_id.clone();
                        this.connections.sign_in = Some(session);
                        this.wait_connection_sign_in(session_id, key, window, cx);
                    }
                    Err(error) => {
                        this.connections.errors.insert(key, error);
                    }
                }
                cx.notify();
            },
        );
    }

    fn wait_connection_sign_in(
        &mut self,
        session_id: String,
        id: String,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let active_session_id = session_id.clone();
        self.rpc_quiet(
            "connectionSignInWait",
            json!({ "sessionId": session_id }),
            window,
            cx,
            move |this, result, _, cx| {
                if this
                    .connections
                    .sign_in
                    .as_ref()
                    .is_none_or(|session| session.session_id != active_session_id)
                {
                    return;
                }
                this.connections.sign_in = None;
                match result.and_then(decode::<Vec<ConnectionStatus>>) {
                    Ok(statuses) => {
                        this.connections.errors.remove(&id);
                        this.connections.statuses = Some(Ok(statuses));
                    }
                    Err(error) => {
                        this.connections.errors.insert(id, error);
                    }
                }
                cx.notify();
            },
        );
    }

    pub(super) fn cancel_connection_sign_in(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(session) = self.connections.sign_in.take() else {
            return;
        };
        cx.notify();
        self.rpc_quiet(
            "connectionSignInCancel",
            json!({ "sessionId": session.session_id }),
            window,
            cx,
            |_, _, _, _| {},
        );
    }

    pub(super) fn connection_settings(&self, cx: &mut Context<Self>) -> Div {
        let checking = self.connections.checking;
        column()
            .flex_1()
            .min_w_0()
            .px(px(POPOVER_PADDING))
            .py(px(UI_SPACING))
            .text_size(px(12.))
            .child(
                row()
                    .justify_between()
                    .child(section_heading("Command-line tools Sift uses"))
                    .child(
                        icon_button(
                            "check-connections",
                            if checking { "Checking…" } else { "Refresh" },
                            IconName::RefreshCw,
                        )
                        .debug_selector(|| "check-connections".into())
                        .disabled(checking)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.check_connections(true, window, cx)
                        })),
                    ),
            )
            .map(|d| match &self.connections.statuses {
                None => d.child(connection_note("Checking…")),
                Some(Err(error)) => d.child(connection_note(error.clone())),
                Some(Ok(statuses)) => d.children(
                    statuses
                        .iter()
                        .enumerate()
                        .map(|(index, status)| self.connection_row(index, status, cx)),
                ),
            })
    }

    fn connection_row(
        &self,
        index: usize,
        status: &ConnectionStatus,
        cx: &mut Context<Self>,
    ) -> Div {
        let (badge, color) = status.badge();
        let id = status.id.clone();
        let busy = self.connections.busy.get(&status.id).copied();
        let error = self.connections.errors.get(&status.id).cloned();
        let sign_in = self
            .connections
            .sign_in
            .as_ref()
            .filter(|session| session.id == status.id)
            .cloned();

        let action_button = self.connection_action_button(status, busy, sign_in.is_some(), cx);

        column()
            .debug_selector(move || format!("connection-{id}"))
            .gap(px(8.))
            .py(px(10.))
            .when(index > 0, |d| {
                d.border_t_1().border_color(rgb(palette().border))
            })
            .child(
                row()
                    .items_start()
                    .gap(px(10.))
                    .child(
                        Icon::new(if status.id == "gh" {
                            IconName::Github
                        } else {
                            IconName::Command
                        })
                        .size(px(16.))
                        .mt(px(1.))
                        .flex_shrink_0()
                        .text_color(rgb(palette().muted)),
                    )
                    .child(
                        column()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .line_height(px(16.))
                            .child(
                                row()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(status.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_color(rgb(palette().muted))
                                            .truncate()
                                            .child(status.description.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(palette().muted))
                                    .whitespace_normal()
                                    .child(status.summary()),
                            ),
                    )
                    .child(
                        row()
                            .flex_shrink_0()
                            .gap(px(8.))
                            .child(
                                row()
                                    .flex_shrink_0()
                                    .gap(px(5.))
                                    .text_size(px(11.))
                                    .line_height(px(16.))
                                    .text_color(rgb(color))
                                    .child(div().size(px(6.)).rounded_full().bg(rgb(color)))
                                    .child(badge),
                            )
                            .when_some(action_button, |d, button| d.child(button)),
                    ),
            )
            .when_some(sign_in, |d, session| {
                d.child(self.connection_sign_in_card(&status.id, session, cx))
            })
            .when_some(error, |d, error| {
                d.child(
                    div()
                        .pl(px(26.))
                        .text_size(px(11.))
                        .line_height(px(15.))
                        .text_color(rgb(palette().danger))
                        .whitespace_normal()
                        .child(error),
                )
            })
    }

    fn connection_action_button(
        &self,
        status: &ConnectionStatus,
        busy: Option<ConnectionAction>,
        signing_in: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let id = status.id.clone();
        if let Some(action) = busy {
            let label = match action {
                ConnectionAction::Installing => "Installing…",
                ConnectionAction::Updating => "Updating…",
                ConnectionAction::StartingSignIn => "Signing in…",
            };
            return Some(
                pill_button(format!("connection-busy-{id}"), label, None)
                    .disabled(true)
                    .into_any_element(),
            );
        }

        if signing_in {
            return None;
        }

        match status.state {
            ConnectionState::Missing if status.can_install => {
                let selector = format!("install-{id}");
                let click_id = id.clone();
                Some(
                    pill_button(selector.clone(), "Install", None)
                        .debug_selector(move || selector.clone())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.install_connection(click_id.clone(), window, cx)
                        }))
                        .into_any_element(),
                )
            }
            ConnectionState::SignedOut if status.can_sign_in => {
                let selector = format!("signin-{id}");
                let click_id = id.clone();
                Some(
                    pill_button(selector.clone(), "Sign in", None)
                        .debug_selector(move || selector.clone())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.start_connection_sign_in(click_id.clone(), window, cx)
                        }))
                        .into_any_element(),
                )
            }
            _ if status.can_update => {
                let selector = format!("update-{id}");
                let click_id = id.clone();
                let tooltip = status
                    .latest_version
                    .as_ref()
                    .map(|latest| format!("Update to v{latest}"))
                    .unwrap_or_else(|| "Update".into());
                Some(
                    pill_button(selector.clone(), "Update", None)
                        .debug_selector(move || selector.clone())
                        .with_tooltip(tooltip)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.update_connection(click_id.clone(), window, cx)
                        }))
                        .into_any_element(),
                )
            }
            _ => None,
        }
    }

    fn connection_sign_in_card(
        &self,
        id: &str,
        session: ConnectionSignInSession,
        cx: &mut Context<Self>,
    ) -> Div {
        let card_selector = format!("signin-card-{id}");
        let url = session.url.clone();
        column()
            .debug_selector(move || card_selector.clone())
            .ml(px(26.))
            .p(px(8.))
            .gap(px(6.))
            .rounded(px(CONTROL_RADIUS))
            .border_1()
            .border_color(rgb(palette().border))
            .bg(rgb(palette().panel))
            .child(
                div()
                    .text_size(px(11.))
                    .line_height(px(15.))
                    .text_color(rgb(palette().muted))
                    .whitespace_normal()
                    .child("One-time code copied. Paste it on GitHub to finish signing in:"),
            )
            .child(
                row()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        row()
                            .gap(px(6.))
                            .child(
                                static_pill()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(session.code.clone()),
                            )
                            .child(CopyButton::new(
                                format!("copy-signin-code-{id}"),
                                session.code,
                                "Copy code",
                            )),
                    )
                    .child(
                        row()
                            .gap(px(6.))
                            .child(
                                pill_button(format!("open-signin-{id}"), "Open GitHub ↗", None)
                                    .on_click(move |_, _, cx| cx.open_url(&url)),
                            )
                            .child(
                                pill_button(format!("cancel-signin-{id}"), "Cancel", None)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.cancel_connection_sign_in(window, cx)
                                    })),
                            ),
                    ),
            )
    }
}

fn connection_note(text: impl Into<SharedString>) -> Div {
    div()
        .py(px(10.))
        .text_color(rgb(palette().muted))
        .child(text.into())
}

#[cfg(test)]
mod tests {
    use super::{ConnectionState, ConnectionStatus};

    #[test]
    fn statuses_summarize_version_account_and_next_step() {
        let status: ConnectionStatus = serde_json::from_value(serde_json::json!({
            "id": "gh",
            "name": "GitHub CLI",
            "description": "Pull request details",
            "state": "ready",
            "path": "/opt/homebrew/bin/gh",
            "source": "homebrew",
            "version": "2.62.0",
            "account": "octocat"
        }))
        .unwrap();
        assert_eq!(status.summary(), "v2.62.0 · Signed in as octocat");

        let outdated = ConnectionStatus {
            latest_version: Some("2.106.1".into()),
            update_available: true,
            can_update: true,
            ..status.clone()
        };
        assert_eq!(
            outdated.summary(),
            "v2.62.0 · Signed in as octocat · v2.106.1 available"
        );

        let signed_out_with_cta = ConnectionStatus {
            state: ConnectionState::SignedOut,
            account: None,
            can_sign_in: true,
            detail: Some("Run gh auth login in a terminal.".into()),
            ..status.clone()
        };
        assert_eq!(signed_out_with_cta.summary(), "v2.62.0 · Not signed in");

        let signed_out_manual = ConnectionStatus {
            can_sign_in: false,
            ..signed_out_with_cta
        };
        assert_eq!(
            signed_out_manual.summary(),
            "v2.62.0 · Not signed in · Run gh auth login in a terminal."
        );

        let missing_with_cta = ConnectionStatus {
            state: ConnectionState::Missing,
            version: None,
            account: None,
            can_install: true,
            detail: Some("Install it with brew install gh.".into()),
            ..status
        };
        assert_eq!(missing_with_cta.summary(), "Not installed");

        let missing_manual = ConnectionStatus {
            can_install: false,
            ..missing_with_cta
        };
        assert_eq!(
            missing_manual.summary(),
            "Not installed · Install it with brew install gh."
        );
    }
}
