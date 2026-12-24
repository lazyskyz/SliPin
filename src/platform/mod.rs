//! 平台层：只面向 Windows x64，集中封装原生窗口 API。
//! 业务代码只调用这里的安全函数，不直接碰 `unsafe`。

pub mod win32;
