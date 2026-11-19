# 后端热点

依赖：D 调度通过。对应 R5。

负责范围：tools、activity、compact home_overview 热点及查询等价性。

验收：Rust SQLite 运行计划、query_ms、字节、范围对照，测试等价/浮点与工具边缘情况；仅保留净收益，若加索引核对写入成本与库大小。

父计划见 ../11-19-serve-overview-optimization/prd.md、design.md 和 implement.md。
