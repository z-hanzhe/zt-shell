//! 单轮生成的生命周期与绑定到具体操作的一次性确认。
use std::{future::Future, sync::Mutex};
use tokio::sync::{oneshot, watch};
use uuid::Uuid;

use crate::ssh::session::wait_for_cancellation;

struct Active {
    id: String,
    cancel: watch::Sender<bool>,
    pending: Option<(String, oneshot::Sender<bool>)>,
}

#[derive(Default)]
pub struct Requests(Mutex<Option<Active>>);

pub struct RequestGuard<'a> {
    requests: &'a Requests,
    id: &'a str,
    pub cancel: watch::Receiver<bool>,
}

impl Requests {
    /// 注册本轮并固定取消信号，进行中的 SSH 操作清理完毕后才允许下一轮。
    pub fn begin<'a>(&'a self, id: &'a str) -> Result<RequestGuard<'a>, String> {
        let mut active = self.0.lock().map_err(|_| "AI 请求状态异常")?;
        if active.is_some() {
            return Err("请等待当前回复完成".into());
        }
        let (sender, cancel) = watch::channel(false);
        *active = Some(Active {
            id: id.into(),
            cancel: sender,
            pending: None,
        });
        Ok(RequestGuard {
            requests: self,
            id,
            cancel,
        })
    }

    /// 只接受对当前请求的停止操作。
    pub fn stop(&self, id: &str) -> Result<(), String> {
        if let Some(active) = self
            .0
            .lock()
            .map_err(|_| "AI 请求状态异常")?
            .as_ref()
            .filter(|a| a.id == id)
        {
            active.cancel.send_replace(true);
        }
        Ok(())
    }

    /// 消耗唯一确认凭据，过期点击和重复确认均不能启动操作。
    pub fn resolve(&self, id: &str, token: &str, allow: bool) -> Result<(), String> {
        let mut state = self.0.lock().map_err(|_| "AI 请求状态异常")?;
        let active = state
            .as_mut()
            .filter(|a| a.id == id && !*a.cancel.borrow())
            .ok_or("操作确认已失效")?;
        if !active.pending.as_ref().is_some_and(|(t, _)| t == token) {
            return Err("操作确认已失效".into());
        }
        let (_, sender) = active.pending.take().ok_or("操作确认已失效")?;
        sender.send(allow).map_err(|_| "操作确认已失效".into())
    }
}

impl RequestGuard<'_> {
    /// 在发送界面通知之前登记确认，避免快速点击与登记竞争。
    pub fn approval(&self) -> Result<(String, oneshot::Receiver<bool>), String> {
        let mut state = self.requests.0.lock().map_err(|_| "AI 请求状态异常")?;
        let active = state
            .as_mut()
            .filter(|a| a.id == self.id && !*a.cancel.borrow())
            .ok_or("已停止生成")?;
        let token = Uuid::new_v4().to_string();
        let (sender, receiver) = oneshot::channel();
        active.pending = Some((token.clone(), sender));
        Ok((token, receiver))
    }

    /// 及时取消网络等待、只读采集和人机确认。
    pub async fn wait<T>(
        &self,
        task: impl Future<Output = Result<T, String>>,
    ) -> Result<T, String> {
        let mut cancel = self.cancel.clone();
        tokio::select! { biased; _ = wait_for_cancellation(&mut cancel) => Err("已停止生成".into()), result = task => result }
    }
}

impl Drop for RequestGuard<'_> {
    /// 无论正常、失败还是窗口关闭都撤销本轮全部授权。
    fn drop(&mut self) {
        if let Ok(mut state) = self.requests.0.lock() {
            if state.as_ref().is_some_and(|a| a.id == self.id) {
                state.take();
            }
        }
    }
}
