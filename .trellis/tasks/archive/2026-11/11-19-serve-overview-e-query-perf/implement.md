# 后端热点

1. 确认前置条件：D 调度通过。
2. 依[父任务步骤](../11-19-serve-overview-optimization/implement.md)实施本项。
3. Rust SQLite 运行计划、query_ms、字节、范围对照，测试等价/浮点与工具边缘情况；仅保留净收益，若加索引核对写入成本与库大小。
4. 记录可复测结果，再由独立检查代理核验。
