# 来源摘要与日期正确性

依赖：A 基线通过。对应 R1、R4。

负责范围：loopback 来源摘要、探测、共享日期、query/api 测试。

验收：核对当前/历史/远端及仅目录证据，秒与毫秒、等价 UTC、跨日和 DST 上下界与索引；公开/旧快照兼容；运行 query 和 api。

父计划见 ../11-19-serve-overview-optimization/prd.md、design.md 和 implement.md。
