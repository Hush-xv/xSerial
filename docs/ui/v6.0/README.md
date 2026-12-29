# xSerial V6.0 · Trice 工具箱设计稿

[12 页全窗 PDF](xSerial-V6.0.pdf) 的前 6 页是浅色，后 6 页是深色。工具箱画布为 1000 × 724，主界面为 1440 × 900。PNG 采用两倍分辨率，同名 SVG 保留可编辑文字与分组，建议使用 Windows 的 Segoe UI、Microsoft YaHei UI 和 Consolas。

| 画面 | 浅色 | 深色 | 评审重点 |
| --- | --- | --- | --- |
| 工程扫描预览 | [PNG](01-scan.png) · [SVG](01-scan.svg) | [PNG](01-scan-dark.png) · [SVG](01-scan-dark.svg) | 扫描预览与生成同屏，变更优先 |
| 字典管理 | [PNG](02-dictionary.png) · [SVG](02-dictionary.svg) | [PNG](02-dictionary-dark.png) · [SVG](02-dictionary-dark.svg) | 浏览与应用分离，下方显示选中 ID 的副本位置 |
| 版本对比 | [PNG](03-compare.png) · [SVG](03-compare.svg) | [PNG](03-compare-dark.png) · [SVG](03-compare-dark.svg) | 将两个新增条目与两处位置变化分开 |
| 编译集成 | [PNG](04-build.png) · [SVG](04-build.svg) | [PNG](04-build-dark.png) · [SVG](04-build-dark.svg) | 按编译前命令、生成副本和构建标识分组 |
| 构建标识不匹配 | [PNG](05-mismatch.png) · [SVG](05-mismatch.svg) | [PNG](05-mismatch-dark.png) · [SVG](05-mismatch-dark.svg) | 持续采集 RX，保留手动选择，提示匹配结果 |
| 恢复自动匹配 | [PNG](06-recovered.png) · [SVG](06-recovered.svg) | [PNG](06-recovered-dark.png) · [SVG](06-recovered-dark.svg) | 同一批 199 B 分为 12 条日志与 1 条构建信息 |
| 恢复前后对照 | [PNG](07-recovery-pair.png) · [SVG](07-recovery-pair.svg) | [PNG](07-recovery-pair-dark.png) · [SVG](07-recovery-pair-dark.svg) | 右侧面板局部并排展示，单独收录 |

## 操作约定

- 顶栏分别显示工程和目标会话。切换主窗口标签不静默更换工具箱目标。若目标已关闭，保留本地操作并禁用会话应用。需要时显式选择其他目标。
- 扫描预览使用独立副本。修改输入后标明旧预览失效，重新扫描后才允许生成。生成只发布副本和登记字典，保留手动选择与暂停显示。仅处于自动模式且等待对应构建标识的会话可以自动重试。
- 日期表示本地登记时间。短标识仅供辨认，匹配使用完整构建标识。位置对应副本。对比时从基准指向当前版本，出现相同版本时提示两者相同。
- 查看字典和导入到库均不直接切换会话。「应用到 VIRT1…」应明确目标、所选版本及重解析影响。已有接收标识与字典冲突时禁止强制解码。
- 「恢复自动匹配」适用于缓存从第一条构建标识开始、同一构建且本机已登记正确字典的情况。找不到字典时引导导入。流中途换版时先保存再分段采集。保留原始 RX，不重新发送。
- 窄窗优先折叠辅助说明与详情，低频操作移入更多菜单，保留目标、停止和恢复入口。长路径支持查看和复制全文。颜色配合文字、图形和选中指示线。

本套静态稿使用虚构的 TriceDemo 数据。扫描数、路径、构建标识、Keil 配置及解码结果均为设计示例，不是设备或工程实测。未接入软件，未验证实际交互、缩放或窗口变化。
