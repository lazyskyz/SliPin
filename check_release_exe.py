#!/usr/bin/env python3
"""发布前检查：exe 不得嵌入构建机绝对路径或本机用户名字段。

依赖 crate 的 file!() 会把编译期绝对路径写进 panic/调试信息，
.cargo/config.toml 的 --remap-path-prefix 负责消除，本脚本负责验收。
"""
import sys

# 只匹配通用的构建机路径特征；不要加入具体便签正文或人名，以免脚本本身泄露个人信息。
PATTERNS = (
    "C:\\Users\\",
    "C:/Users/",
    "D:\\Files\\",
    "D:/Files/",
    "Administrator",
    "WorkBuddy",
)


def main() -> int:
    path = sys.argv[1] if len(sys.argv) > 1 else "target/x86_64-pc-windows-gnu/release/SliPin.exe"
    data = open(path, "rb").read()
    hits = [
        s for s in PATTERNS
        if s.encode("utf-8") in data or s.encode("utf-16le") in data
    ]
    if hits:
        print("FAIL: exe 含构建机路径/用户名字符串: " + ", ".join(hits))
        return 1
    print("OK: exe 未含构建机路径/用户名字符串")
    return 0


if __name__ == "__main__":
    sys.exit(main())
