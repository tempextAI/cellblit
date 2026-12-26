//! Shared Personal OS demo console fixture for `tests/personal_os_projection.rs`.

use cellblit::projection::{
    ActionDescriptor, ActionId, ActionIntent, AppDescribe, DisplayMode, MediaClass,
    MediaFallbackDescriptor, MediaTier, PendingHilCard, ProjectedNode, ProjectionError,
    ProjectionFrame, SemanticNodeId, SideEffectClass, StateDiffEntry, SteeringCustody,
    TargetBinding, ZONE_FOOTER_CONSOLE, ZONE_HEADER_STATUS, ZONE_NAV_TREE, ZONE_STAGE_VIEWPORT,
};
use cellblit::renderer::Rect;

#[derive(Clone, Debug)]
pub struct DemoConsoleState {
    pub binding: TargetBinding,
    pub display_mode: DisplayMode,
    pub media_tier: MediaTier,
    pub selected_job: String,
    pub active_focus: SemanticNodeId,
    pub document_scroll_row: u32,
    pub secret_token: String,
    pub hil_pending: bool,
    pub reducer_calls: u64,
}

impl DemoConsoleState {
    pub fn new() -> Result<Self, ProjectionError> {
        Ok(Self {
            binding: TargetBinding {
                workspace_id: "ws:recovery".to_owned(),
                dock_anchor: "dock:main-console".to_owned(),
                pane_id: "pane-01".to_owned(),
                host_job_id: "node-a:job-01".to_owned(),
                view_id: "view-01".to_owned(),
                state_rev: 1,
                layout_rev: 1,
                frame_rev: 1,
            },
            display_mode: DisplayMode::CalmDefault,
            media_tier: MediaTier::M3PlainSerial,
            selected_job: "node-a:job-01".to_owned(),
            active_focus: SemanticNodeId::new("node:job.node-a-01")?,
            document_scroll_row: 14,
            secret_token: "TOP-SECRET-RECOVERY-TOKEN-991".to_owned(),
            hil_pending: true,
            reducer_calls: 0,
        })
    }

    pub fn describe(&self) -> Result<AppDescribe, ProjectionError> {
        AppDescribe::new(
            "cellblit-shell",
            self.media_tier,
            vec![
                ActionDescriptor::new(
                    ActionId::new("os.summon")?,
                    SideEffectClass::StateLocal,
                    "Open ambient summon bar",
                    false,
                ),
                ActionDescriptor::new(
                    ActionId::new("os.inspect.toggle")?,
                    SideEffectClass::StateLocal,
                    "Toggle Inspector Mode",
                    false,
                ),
                ActionDescriptor::new(
                    ActionId::new("os.yield_all")?,
                    SideEffectClass::StateLocal,
                    "Yield all agent steer roles",
                    false,
                ),
                ActionDescriptor::new(
                    ActionId::new("nav.select")?,
                    SideEffectClass::StateLocal,
                    "Select workspace job in navigation tree",
                    true,
                ),
                ActionDescriptor::new(
                    ActionId::new("nav.focus")?,
                    SideEffectClass::StateLocal,
                    "Move keyboard focus to target",
                    true,
                ),
                ActionDescriptor::new(
                    ActionId::new("hil.approve")?,
                    SideEffectClass::ExternalEffect,
                    "Approve pending human-in-the-loop decision",
                    true,
                ),
                ActionDescriptor::new(
                    ActionId::new("hil.reject")?,
                    SideEffectClass::ExternalEffect,
                    "Reject pending human-in-the-loop decision",
                    true,
                ),
                ActionDescriptor::new(
                    ActionId::new("palette.open")?,
                    SideEffectClass::StateLocal,
                    "Open command palette",
                    false,
                ),
            ],
            vec![
                "selected_job".to_owned(),
                "display_mode".to_owned(),
                "document_scroll_row".to_owned(),
            ],
            vec!["sensitive=true fields redacted on app.observe".to_owned()],
        )
    }

    pub fn project(
        &self,
        steering: Option<SteeringCustody>,
    ) -> Result<ProjectionFrame, ProjectionError> {
        let describe = self.describe()?;
        let header_id = SemanticNodeId::new(ZONE_HEADER_STATUS)?;
        let nav_id = SemanticNodeId::new(ZONE_NAV_TREE)?;
        let stage_id = SemanticNodeId::new(ZONE_STAGE_VIEWPORT)?;
        let footer_id = SemanticNodeId::new(ZONE_FOOTER_CONSOLE)?;

        let header_text = match self.display_mode {
            DisplayMode::CalmDefault => "Workspace: recovery | Status: OK | Summon".to_owned(),
            DisplayMode::Inspector => {
                "Workspace: recovery | mesh=node-a | tau_LCB=0.84 | D_X=0.04 U_X=0.12 | leases=1"
                    .to_owned()
            }
        };

        let job1_id = SemanticNodeId::new("node:job.node-a-01")?;
        let job42_id = SemanticNodeId::new("node:job.node-a-42")?;
        let doc_img_id = SemanticNodeId::new("node:stage.diagram-preview")?;
        let doc_chart_id = SemanticNodeId::new("node:stage.latency-chart")?;
        let doc_audio_id = SemanticNodeId::new("node:stage.alert-audio")?;
        let secret_id = SemanticNodeId::new("node:stage.recovery-passphrase")?;
        let hil_id = SemanticNodeId::new("node:footer.hil-release-42")?;

        let raw_pixels = vec![0x42_u8; 64 * 32 * 4];
        let img_media = self.media_tier.project_media(
            doc_img_id.clone(),
            Some(ActionId::new("nav.focus")?),
            Rect::new(24, 2, 40, 12),
            MediaClass::RasterImage,
            MediaFallbackDescriptor::raster_image(
                64,
                32,
                &raw_pixels,
                "Job node-a:job-42 crash topology screenshot",
            ),
        );
        let chart_media = self.media_tier.project_media(
            doc_chart_id.clone(),
            None,
            Rect::new(24, 15, 40, 6),
            MediaClass::ChartWaveform,
            MediaFallbackDescriptor::chart(
                vec![
                    ("p50_us".to_owned(), "420".to_owned()),
                    ("p99_us".to_owned(), "1850".to_owned()),
                ],
                "Frame latency distribution",
            ),
        );
        let audio_media = self.media_tier.project_media(
            doc_audio_id.clone(),
            None,
            Rect::new(24, 22, 40, 2),
            MediaClass::Audio,
            MediaFallbackDescriptor::audio_caption(
                "Alert chime: job node-a:job-42 requires review",
            ),
        );

        let mut nodes = vec![
            ProjectedNode::zone_root(
                header_id,
                "Header Status",
                Rect::new(0, 0, 160, 1),
                vec![
                    ActionId::new("os.summon")?,
                    ActionId::new("os.inspect.toggle")?,
                    ActionId::new("os.yield_all")?,
                ],
            )
            .with_text_value(header_text),
            ProjectedNode::zone_root(
                nav_id.clone(),
                "Navigation Tree",
                Rect::new(0, 1, 24, 46),
                vec![ActionId::new("nav.select")?, ActionId::new("nav.focus")?],
            ),
            ProjectedNode::new(
                job1_id.clone(),
                Some(nav_id.clone()),
                nav_id.clone(),
                "treeitem",
                if self.display_mode == DisplayMode::Inspector {
                    "node-a:job-01 (tes://node-a/job/01)"
                } else {
                    "Build monitor"
                },
                Rect::new(1, 2, 22, 1),
            )
            .with_actions(vec![
                ActionId::new("nav.select")?,
                ActionId::new("nav.focus")?,
            ])
            .with_focused(self.active_focus == job1_id)
            .with_state_if(self.selected_job == "node-a:job-01", "selected"),
            ProjectedNode::new(
                job42_id.clone(),
                Some(nav_id.clone()),
                nav_id,
                "treeitem",
                if self.display_mode == DisplayMode::Inspector {
                    "node-a:job-42 (tes://node-a/job/42)"
                } else {
                    "Release check [ATTENTION]"
                },
                Rect::new(1, 3, 22, 1),
            )
            .with_actions(vec![
                ActionId::new("nav.select")?,
                ActionId::new("nav.focus")?,
            ])
            .with_focused(self.active_focus == job42_id)
            .with_state_if(self.selected_job == "node-a:job-42", "selected"),
            ProjectedNode::zone_root(
                stage_id.clone(),
                "Stage Viewport",
                Rect::new(24, 1, 136, 46),
                vec![ActionId::new("nav.focus")?],
            )
            .with_text_value(format!(
                "job={} scroll_row={}",
                self.selected_job, self.document_scroll_row
            )),
            ProjectedNode::new(
                doc_img_id,
                Some(stage_id.clone()),
                stage_id.clone(),
                "img",
                "Crash topology preview",
                Rect::new(24, 2, 40, 12),
            )
            .with_actions(vec![ActionId::new("nav.focus")?])
            .with_media(img_media),
            ProjectedNode::new(
                doc_chart_id,
                Some(stage_id.clone()),
                stage_id.clone(),
                "figure",
                "Frame latency chart",
                Rect::new(24, 15, 40, 6),
            )
            .with_media(chart_media),
            ProjectedNode::new(
                doc_audio_id,
                Some(stage_id.clone()),
                stage_id.clone(),
                "status",
                "Alert audio caption",
                Rect::new(24, 22, 40, 2),
            )
            .with_media(audio_media),
            ProjectedNode::new(
                secret_id,
                Some(stage_id.clone()),
                stage_id,
                "textbox",
                "Recovery passphrase",
                Rect::new(24, 25, 40, 1),
            )
            .with_text_value(self.secret_token.clone())
            .with_sensitive(true),
            ProjectedNode::zone_root(
                footer_id.clone(),
                "Footer Console",
                Rect::new(0, 47, 160, 3),
                vec![
                    ActionId::new("hil.approve")?,
                    ActionId::new("hil.reject")?,
                    ActionId::new("palette.open")?,
                ],
            ),
        ];

        let mut pending_hil = Vec::new();
        if self.hil_pending {
            let card = PendingHilCard::new(
                "hil-release-42",
                "[PENDING_HIL] Approve deployment gate for node-a:job-42",
                ActionId::new("hil.approve")?,
                ActionId::new("hil.reject")?,
            )?;
            nodes.push(
                ProjectedNode::new(
                    hil_id,
                    Some(footer_id.clone()),
                    footer_id,
                    "alert",
                    card.summary(),
                    Rect::new(1, 48, 80, 1),
                )
                .with_actions(vec![
                    card.approve_action().clone(),
                    card.reject_action().clone(),
                ])
                .with_state_if(true, "pending_hil"),
            );
            pending_hil.push(card);
        }

        ProjectionFrame::try_new(
            self.binding.clone(),
            self.display_mode,
            describe,
            nodes,
            pending_hil,
            steering,
        )
    }

    pub fn apply_action(&mut self, intent: &ActionIntent) -> Result<Vec<StateDiffEntry>, String> {
        self.reducer_calls = self.reducer_calls.saturating_add(1);
        match intent.action_id.as_str() {
            "nav.select" => {
                let requested = intent
                    .arg("addr")
                    .ok_or_else(|| "nav.select requires arg `addr`".to_owned())?;
                let old_job = std::mem::replace(&mut self.selected_job, requested.to_owned());
                self.active_focus = intent.target_node_id.clone();
                self.binding.host_job_id = requested.to_owned();
                self.binding.state_rev = self.binding.state_rev.saturating_add(1);
                self.binding.frame_rev = self.binding.frame_rev.saturating_add(1);
                Ok(vec![StateDiffEntry {
                    key: "selected_job".to_owned(),
                    before: old_job,
                    after: requested.to_owned(),
                }])
            }
            "os.inspect.toggle" => {
                let before = format!("{:?}", self.display_mode);
                self.display_mode = match self.display_mode {
                    DisplayMode::CalmDefault => DisplayMode::Inspector,
                    DisplayMode::Inspector => DisplayMode::CalmDefault,
                };
                self.binding.state_rev = self.binding.state_rev.saturating_add(1);
                self.binding.frame_rev = self.binding.frame_rev.saturating_add(1);
                Ok(vec![StateDiffEntry {
                    key: "display_mode".to_owned(),
                    before,
                    after: format!("{:?}", self.display_mode),
                }])
            }
            other => Err(format!("unhandled action in demo reducer: {other}")),
        }
    }
}
