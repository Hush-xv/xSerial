use super::*;
fn heading(num: &'static str, name: &'static str, p: Palette) -> Div {
    row()
        .gap_3()
        .h_9()
        .child(
            div()
                .bg(p.selected)
                .rounded_md()
                .px_2()
                .py_1()
                .text_color(p.blue)
                .child(num),
        )
        .child(title(name))
        .child(spacer())
}
impl Toolbox {
    pub(super) fn integration(&self, p: Palette, cx: &Context<Self>) -> Div {
        let project = self.project(cx);
        let mut bar = band(p, 50.).bg(p.bg).child(label("开发环境", p));
        for (i, name) in ["Keil MDK", "IAR", "Makefile", "CMake"]
            .into_iter()
            .enumerate()
        {
            bar = bar.child(
                mark(btn(("ide", i), name), self.ide == i, p).on_click(cx.listener(
                    move |s, _, _, cx| {
                        s.ide = i;
                        cx.notify()
                    },
                )),
            )
        }
        let verified = self.checked.as_ref();
        bar = bar.child(spacer()).child(
            div()
                .text_color(if verified.is_some() { p.good } else { p.sub })
                .child(verified.map_or_else(
                    || "生成文件待检查".into(),
                    |id| format!("✓ 生成文件  {}", &id[..12]),
                )),
        );
        let instructions = [
            "Options for Target  →  User  →  Before Build/Rebuild     每次构建前执行，返回非零时停止编译。",
            "Options  →  Build Actions  →  Pre-build     每次构建前执行，检查失败返回码。",
            "把 OBJECTS 换成实际对象列表，在编译前执行。首次配置前请先生成副本。",
            "在目标定义后添加命令，把 app 换成实际目标名。首次配置前请先生成副本。",
        ];
        let output = project.output.join("current");
        let snippet = project.command(self.ide);
        let valid = snippet.is_ok();
        let text = snippet.unwrap_or_else(|e| e.to_string());
        let section = || {
            div()
                .flex()
                .flex_col()
                .gap_3()
                .py_3()
                .px_5()
                .border_b_1()
                .border_color(p.edge)
                .flex_shrink_0()
        };
        let command = section()
            .child(
                heading("1", "配置编译前命令", p).child(
                    copy_button("cmd", "复制命令", text.clone(), cx)
                        .outline()
                        .disabled(!valid),
                ),
            )
            .child(div().ml_10().child(instructions[self.ide]))
            .child(
                mono(text)
                    .ml_10()
                    .bg(p.panel)
                    .rounded_md()
                    .p_3()
                    .text_color(if valid { p.ink } else { p.bad }),
            )
            .child(
                label(
                    if self.ide < 2 {
                        "显示自动折行，复制后为单行命令。"
                    } else {
                        "保留命令中的换行与缩进，新增或移除源文件后请核对工程列表。"
                    },
                    p,
                )
                .ml_10()
                .text_size(px(12.)),
            );
        let mut paths = section().child(heading("2", "配置源码和头文件路径", p));
        for (dir, name) in [("src", "编译源文件"), ("generated", "头文件目录")] {
            let path = output.join(dir).display().to_string();
            paths = paths.child(
                row()
                    .ml_10()
                    .gap_3()
                    .child(label(name, p).w_24())
                    .child(icon(I::FolderOpen))
                    .child(
                        mono(if valid { path.clone() } else { "—".into() })
                            .min_w_0()
                            .flex_1()
                            .truncate(),
                    )
                    .when(verified.is_some(), |d| {
                        d.child(div().text_color(p.good).child("✓ 已生成"))
                    })
                    .child(copy_button(dir, "复制路径", path, cx).disabled(!valid)),
            );
        }
        paths =
            paths.child(div().ml_10().text_color(p.tx).child(
                "请用生成副本替换参与编译的原文件，避免重复编译。保留 Trice 运行库和配置。",
            ));
        let rx = self.target.as_ref().and_then(|t| t.received.as_ref());
        let status = match (rx, verified) {
            (Some(id), Some(p)) if p == id => "收到相同构建标识",
            (Some(_), Some(_)) => "接收标识不一致，请核对目标和版本",
            (Some(_), None) => "收到标识，请先检查生成文件",
            _ if self.target.is_none() => "目标已失效，请重新选择",
            _ => "等待目标会话收到构建标识",
        };
        let example = concat!(
            "#include \"xserial_build.h\"\n",
            "// 将 write_bytes 替换为工程的二进制发送接口\n",
            "write_bytes(XSERIAL_BUILD_RECORD, sizeof(XSERIAL_BUILD_RECORD));"
        );
        let toggle = btn(
            "example",
            if self.example {
                "收起示例"
            } else {
                "查看示例"
            },
        )
        .outline()
        .on_click(cx.listener(|s, _, _, cx| {
            s.example = !s.example;
            cx.notify()
        }));
        let header = "generated/xserial_build.h";
        let identity = section()
            .child(heading("3", "发送构建标识", p).child(toggle))
            .child(div().ml_10().child(
                "日志流开始时发送 xserial_build.h 中的 XSERIAL_BUILD_RECORD，包含末尾零字节。",
            ))
            .child(
                row()
                    .ml_10()
                    .gap_3()
                    .child(mono(format!("current/{header}")))
                    .child(
                        copy_button(
                            "header",
                            "复制路径",
                            output.join(header).display().to_string(),
                            cx,
                        )
                        .disabled(!valid),
                    ),
            )
            .when(self.example, |d| {
                d.child(mono(example).ml_10().bg(p.panel).p_2())
            })
            .child(
                row()
                    .ml_10()
                    .gap_3()
                    .child(label("接收验证", p))
                    .child(icon(I::Clock))
                    .child(status),
            );
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(bar)
            .child(
                div()
                    .id("integration-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(command)
                    .child(paths)
                    .child(identity),
            )
            .child(
                band(p, 42.)
                    .child(label("仅检查本地生成文件 · IDE 配置及编译结果待验证", p))
                    .child(spacer())
                    .child(
                        btn("verify", "检查生成文件")
                            .icon(icon(I::RefreshCw))
                            .disabled(self.busy || !valid)
                            .on_click(cx.listener(|s, _, _, cx| {
                                let pr = s.project(cx);
                                s.checked = None;
                                s.task(
                                    "正在校验副本、头文件和本地字典…",
                                    move || Ok(Outcome::Checked(pr.verify()?)),
                                    cx,
                                )
                            })),
                    ),
            )
    }
}
