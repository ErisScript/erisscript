## Summary / 概要

<!-- Briefly describe what this PR changes and why. / 変更内容と理由を簡潔に記述してください。 -->

## Related Issue / 関連 Issue

<!-- e.g. Closes #123 -->

## Change Type / 変更種別

- [ ] Bug fix / バグ修正 (`bug`)
- [ ] Feature / 機能追加 (`enhancement`)
- [ ] Performance / 性能改善 (`performance`)
- [ ] Documentation / ドキュメント (`documentation`)
- [ ] CI / Release / Tooling (`area:ci-release`)

## Verification Checklist / 検証チェックリスト

- [ ] `eris check` passes on changed files / 変更ファイルの型チェック通過
- [ ] Language tests pass (`bash tests/run_tests.sh --cases-only`)
- [ ] Verification suite passes (`bash scripts/verify_v120.sh` / `bash scripts/verify_pkg.sh`)
- [ ] If `selfhost/` changed: rebuilt Stage 2 & Stage 3 and verified bit-for-bit match / セルフホスト変更時は固定点一致を確認
- [ ] If benchmarks changed: included variance (median ± sd, min–max) and verified identical stdout / ベンチマーク変更時は分散と出力一致を記載
- [ ] Updated docs / README where relevant / 必要に応じてドキュメント更新済み
