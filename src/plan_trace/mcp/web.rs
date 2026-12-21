use super::*;
use wasm_bindgen::prelude::*;

#[wasm_bindgen(inline_js = r#"
export function openFemLink() {
  const base = location.origin + "/api/fem-mcp/";
  const link = {owner:"", code:"", error:"", pending:"", stopped:false};
  const post = async (route,data={}) => {
    const headers = {"Content-Type":"application/json"};
    if(link.owner) headers.Authorization = "Bearer " + link.owner;
    const res=await fetch(base+route,{method:"POST",body:JSON.stringify(data),headers,
      credentials:"omit",cache:"no-store",keepalive:route==="close",redirect:"error",signal:AbortSignal.timeout(16000)});
    if(!res.ok) throw Error("HTTP "+res.status);
    return res.json();
  };
  const close = () => {
    link.stopped=true;
    link.error ||= "Сеанс MCP закрыт";
    link.pending="";
    window.removeEventListener("pagehide",close);
    if(link.owner) post("close").catch(()=>{});
    link.owner="";
  };
  window.addEventListener("pagehide",close);
  const fail=e=>{if(!link.stopped) link.error="MCP: "+e.message;close();};
  async function poll(){
    while(!link.stopped){
      const since=Date.now();
      const msg=await post("poll");
      if (link.stopped) return;
      link.code=msg.code;
      if(msg.call){link.since=since;link.pending=JSON.stringify(msg.call);return;}
    }
  }
  post("open").then(v=>{
    link.owner=v.owner;
    if(link.stopped){close();return;}
    link.code=v.code;
    return poll();
  }).catch(fail);
  return {close,read:key=>{
    if(link.pending && Date.now()-link.since>20000) fail(Error("Команда просрочена. Подключитесь заново"));
    return key==="url"?base+"mcp":link[key];
  },send:body=>{
    link.pending="";
    post("reply",JSON.parse(body)).then(poll).catch(fail);
  }};
}
"#)]
extern "C" {
    type Browser;
    #[wasm_bindgen(js_name=openFemLink)]
    fn open() -> Browser;
    #[wasm_bindgen(method)]
    fn read(this: &Browser, key: &str) -> String;
    #[wasm_bindgen(method)]
    fn send(this: &Browser, body: &str);
    #[wasm_bindgen(method)]
    fn close(this: &Browser);
}
pub(super) struct Link(Browser);
impl Drop for Link {
    fn drop(&mut self) {
        self.0.close();
    }
}
impl Link {
    pub(super) fn start(_: egui::Context) -> Self {
        Self(open())
    }
    pub(super) fn code(&self) -> Option<String> {
        if self.0.read("owner").is_empty() {
            None
        } else {
            Some(self.0.read("code"))
        }
    }
    pub(super) fn url(&self) -> String {
        self.0.read("url")
    }
    pub(super) fn next(&mut self) -> Result<Option<Value>, String> {
        let error = self.0.read("error");
        if !error.is_empty() {
            return Err(error);
        }
        let call = self.0.read("pending");
        if call.is_empty() {
            Ok(None)
        } else {
            serde_json::from_str(&call)
                .map(Some)
                .map_err(|e| e.to_string())
        }
    }
    pub(super) fn reply(&self, value: Value) {
        self.0.send(&value.to_string());
    }
}
