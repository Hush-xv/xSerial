# 参与 xSerial · Contributing

欢迎先用[虚拟演示](docs/demo.md)复现问题。请在 [Issues](https://github.com/Hush-xv/xSerial/issues) 搜索已有报告，注明版本、操作、预期与实际结果。使用中文或英文均可。

Start with the [virtual demos](docs/demo.md). Search existing issues and include the version, steps, expected and observed results. Chinese and English are both welcome.

## 从哪里开始 · First contributions

- 文档 / Docs — Follow the [setup guide](docs/development.md) on a clean Windows profile and flag missing prerequisites.
- 样例 / Fixtures — Suggest a synthetic CSV with a known peak and expected timestamp, or a minimal Trice stream with expected IDs.
- 性能 / Performance — Compare the same fixture, build profile and batch size. Include medians and tail latency. See [benchmark notes](docs/trice-performance.md).

## 提交流程 · Review

1. 先讨论较大改动，明确验收条件。Agree on scope and acceptance criteria before substantial work.
2. 一次只解决一个问题。Keep changes focused. Explain the failure and provide a minimal reproduction and before/after evidence.
3. 运行相关测试并标明未验证部分。List exact commands and distinguish simulation, virtual pairs and physical hardware. Windows CI checks the workspace and simulator helpers.
4. 提交前清除隐私信息。Use synthetic samples only. Exclude device identifiers, customer data, private paths, real captures, keys and proprietary code. Do not post sensitive vulnerability details publicly.

请尊重其他参与者，评审只讨论可复现行为与代码。Discuss behavior and code respectfully. Maintainers check scope, provenance, regressions and privacy before merging.

自研代码尚未另行授权。提交代码前请先与维护者确认贡献授权安排。第三方条款保持不变。This guide grants no license. Discuss contribution terms with the maintainer before sending code. Existing third-party terms continue to apply.
