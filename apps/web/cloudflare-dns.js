/* Shared UI fixture for the web console and the packaged desktop settings window. */
(() => {
  const zones = new Map([
    ['example.net', [
      {id:1,type:'A',name:'home',value:'192.0.2.24',ttl:300},
      {id:2,type:'CNAME',name:'www',value:'home.example.net',ttl:300},
      {id:3,type:'TXT',name:'@',value:'site=home-lab',ttl:3600}
    ]],
    ['example.org', [{id:4,type:'AAAA',name:'lab',value:'2001:db8::20',ttl:300}]]
  ]);
  const types = ['A','AAAA','CNAME','TXT'];
  const esc = (s) => String(s).replace(/[&<>"']/g,ch => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[ch]));
  const fqdn = (name,zone) => name === '@' ? zone : name + '.' + zone;
  const hostname = /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?)*\.?$/i;
  let connected = false;
  let zone = 'example.net';
  let nextId = 5;

  const style = `
    :host {display:block; min-width:0; color:var(--hsm-text,var(--label,CanvasText)); font:14px/1.5 -apple-system,BlinkMacSystemFont,"Segoe UI",sans-serif; --line:var(--hsm-line,var(--separator,light-dark(#d9dee6,#414853))); --muted:var(--hsm-muted,var(--secondary-label,light-dark(#555f6e,#b3bdca))); --surface:var(--hsm-panel,var(--settings-bg,Canvas)); --soft:var(--hsm-rail,light-dark(#f5f7fa,#212630)); --accent:var(--hsm-link,light-dark(#294fbd,#a7baff)); container-type:inline-size}
    *,*::before,*::after {box-sizing:border-box} h2,h3,p,fieldset {margin:0} h2 {font-size:17px} h3 {font-size:15px} small,.muted {color:var(--muted)} small {font-size:12px}
    button,select,input {font:inherit;color:inherit} button,select,input {border:1px solid var(--line);border-radius:7px;background:var(--surface);padding:7px 10px;min-height:36px}
    button {cursor:pointer;white-space:nowrap;font-weight:550} button:hover {background:var(--soft)} button:focus-visible,input:focus-visible,select:focus-visible {outline:2px solid var(--accent);outline-offset:2px}
    .primary,.primary:hover {color:white;background:#3355ca;border-color:#3355ca} .danger {color:light-dark(#ad3027,#ffa69f)} .quiet {background:transparent}
    .connection,.records {border:1px solid var(--line);border-radius:10px;background:var(--surface);padding:18px} .records {margin-top:16px}
    .heading,.brand,.tools,.actions {display:flex;align-items:center;gap:10px}.heading,.tools {justify-content:space-between;flex-wrap:wrap}.brand {min-width:0}
    .mark {display:grid;place-items:center;width:38px;height:38px;border-radius:9px;background:light-dark(#fff1e4,#392c22);color:light-dark(#a44909,#ffaf73);flex:none}
    .status {font-size:12px;color:var(--muted)}.ok {color:light-dark(#237046,#8bd8a9)} .connection p {margin:12px 0;color:var(--muted)}
    .tools {margin:14px 0 10px}.tools label {display:flex;align-items:center;gap:8px;color:var(--muted)} .items {list-style:none;padding:0;margin:0}
    li {display:grid;grid-template-columns:52px minmax(0,1fr) auto;gap:10px;align-items:center;padding:11px 0;border-top:1px solid var(--line)}
    li b {display:block;overflow-wrap:anywhere} li small {display:block;overflow-wrap:anywhere;font-family:ui-monospace,monospace}
    .type {align-self:start;text-align:center;background:var(--soft);border-radius:5px;padding:3px 4px;color:var(--muted);font:600 12px/1.5 ui-monospace,monospace}
    .actions {justify-content:flex-end;flex-wrap:wrap;gap:6px}.empty {padding:16px 0;color:var(--muted)}
    dialog {color:inherit;background:var(--surface);width:min(400px,calc(100vw - 28px));max-height:85vh;overflow:auto;border:1px solid var(--line);padding:20px;border-radius:12px}dialog::backdrop {background:#10203465}
    dialog p {color:var(--muted);overflow-wrap:anywhere}dialog form {display:grid;gap:12px}form label {display:grid;gap:3px;font-size:13px;font-weight:550}form .pair {display:grid;grid-template-columns:1fr 1fr;gap:10px}input {min-width:0;width:100%} .target {background:var(--soft);border-radius:6px;padding:10px;overflow-wrap:anywhere}
    @container (max-width:530px) {.connection,.records {padding:13px}.items li {grid-template-columns:47px minmax(0,1fr)}li .actions {grid-column:2;justify-content:start}button,select,input {min-height:44px}.tools {align-items:flex-end}.tools label {display:grid;gap:3px}}
  `;
  class CloudflareDns extends HTMLElement {
    constructor() {
      super();
      this.attachShadow({mode:'open'});
      this.shadowRoot.addEventListener('click',event => {
        const button = event.target.closest('button[data-action]');
        if (button) this.action(button.dataset.action,Number(button.dataset.id));
      });
      this.shadowRoot.addEventListener('change',event => {
        if (event.target.name === 'zone') {
          zone = event.target.value;
          this.render();
          this.shadowRoot.querySelector('[name=zone]').focus();
        }
      });
    }
    connectedCallback() { this.render(); }

    render() {
      const list = zones.get(zone);
      const action = connected ? 'disconnect' : 'connect';
      const rows = list.map(r => `<li><span class="type">${r.type}</span><div><b>${esc(fqdn(r.name,zone))}</b><small>${esc(r.value)} · TTL ${r.ttl}초</small></div>
        <div class="actions"><button data-action="edit" data-id="${r.id}" aria-label="${esc(fqdn(r.name,zone))} 편집">편집</button><button class="quiet" data-action="remove" data-id="${r.id}" aria-label="${esc(fqdn(r.name,zone))} 삭제">삭제</button></div></li>`).join('');
      this.shadowRoot.innerHTML = `<style>${style}</style><section class="connection">
        <div class="heading"><div class="brand"><span class="mark" aria-hidden="true"><svg width="23" height="23" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round"><path d="M5.5 17a4 4 0 0 1 .1-8 6 6 0 0 1 11.5 1.2A3.5 3.5 0 1 1 18 17Z"/><path d="M8 20h9"/></svg></span><div><h2>Cloudflare</h2><span class="status ${connected?'ok':''}">${connected?'데모 계정 연결됨':'계정 미연결'}</span></div></div><button class="${connected?'quiet':'primary'}" data-action="${action}">${connected?'연결 해제':'연결 미리보기'}</button></div>
        <p>예시 계정으로 DNS 관리를 체험합니다. 변경은 현재 창에서만 적용됩니다.</p></section>
        ${connected?`<section class="records"><div class="heading"><h2>DNS 레코드</h2><small>${list.length}개</small></div><div class="tools"><label>도메인<select name="zone">${[...zones.keys()].map(z=>`<option ${z===zone?'selected':''}>${z}</option>`).join('')}</select></label><button class="primary" data-action="add">레코드 추가</button></div><ul class="items">${rows}</ul>${list.length?'':'<p class="empty">이 도메인에 등록된 레코드가 없습니다.</p>'}</section>`:''}
        <dialog aria-labelledby="cf-title"></dialog>`;
    }

    dialog(title,body,label,commit,focusAfter,danger = false) {
      const dlg = this.shadowRoot.querySelector('dialog');
      dlg.innerHTML = `<form><h2 id="cf-title">${title}</h2>${body}<div class="actions"><button type="button" data-action="cancel" autofocus>취소</button><button class="${danger?'danger':'primary'}" type="submit">${label}</button></div></form>`;
      const form = dlg.querySelector('form');
      form.onsubmit = event => {
        event.preventDefault();
        if (commit(form) === false) return;
        dlg.close(); this.render(); this.shadowRoot.querySelector(focusAfter)?.focus();
      };
      dlg.showModal();
    }

    action(action,id) {
      const dlg = this.shadowRoot.querySelector('dialog');
      if (action === 'cancel') { dlg.close(); return; }
      if (action === 'connect') {
        this.dialog('데모 계정을 연결할까요?', '<p>예시 도메인 두 곳의 DNS 레코드를 조회하고 편집할 수 있습니다.</p><div class="target">example.net · example.org</div>', '데모 연결',()=>{connected=true;},'[name=zone]');
        return;
      }
      if (!connected) return;
      if (action === 'disconnect') {
        this.dialog('데모 연결을 해제할까요?', '<p>다시 연결하면 이 창에서 편집한 예시 레코드를 확인할 수 있습니다.</p>','연결 해제',()=>{connected=false;},'[data-action=connect]');
        return;
      }
      const list = zones.get(zone);
      const record = list.find(item => item.id === id);
      if (action === 'remove' && record) {
        this.dialog('DNS 레코드를 삭제할까요?',`<div class="target"><b>${esc(fqdn(record.name,zone))}</b><br>${record.type} · ${esc(record.value)}</div>`,'삭제',()=>{list.splice(list.indexOf(record),1);},'[data-action=add]',true);
      } else if (action === 'add' || (action === 'edit' && record)) this.edit(list,record);
    }

    edit(list,record) {
      const draft = record || {type:'A',name:'',value:'',ttl:300};
      const formBody = `<p>${zone}</p><div class="pair"><label>유형<select name="type">${types.map(t=>`<option ${t===draft.type?'selected':''}>${t}</option>`).join('')}</select></label>
        <label>TTL (초)<input name="ttl" type="number" min="60" max="86400" value="${draft.ttl}" required></label></div>
        <label>이름<input name="name" value="${esc(draft.name)}" placeholder="@ 또는 www" maxlength="253" required></label><label>값<input name="value" value="${esc(draft.value)}" maxlength="255" required></label>`;
      this.dialog(record?'DNS 레코드 편집':'DNS 레코드 추가',formBody,'저장',form=>{
        const f = form.elements, name = f.name.value.trim().toLowerCase(), type = f.type.value, value = f.value.value.trim();
        const invalid = (input,message) => {input.setCustomValidity(message);input.reportValidity();input.setCustomValidity('');return false;};
        if (name !== '@' && (!name.split('.').every(part=>/^([a-z0-9_](?:[a-z0-9_-]{0,61}[a-z0-9_])?|\*)$/i.test(part)) || fqdn(name,zone).length > 253)) return invalid(f.name,'@ 또는 도메인 기준의 짧은 이름을 입력하세요.');
        if (!validValue(type,value)) return invalid(f.value,({A:'IPv4 주소를 입력하세요.',AAAA:'IPv6 주소를 입력하세요.',CNAME:'대상의 호스트 이름을 입력하세요.',TXT:'텍스트 값을 입력하세요.'})[type]);
        if (list.some(r=>r!==record && r.name===name && (type==='CNAME'||r.type==='CNAME'||(r.type===type&&r.value===value)))) return invalid(f.name,'같은 이름에 충돌하는 레코드가 있습니다.');
        const next = {type,name,value,ttl:Number(f.ttl.value)};
        if (record) Object.assign(record,next); else list.push({...next,id:nextId++});
      },'[data-action=add]');
    }
  }
  function validValue(type,value) {
    if (type === 'A') return value.split('.').length===4 && value.split('.').every(p=>/^(0|[1-9]\d{0,2})$/.test(p) && Number(p)<256);
    if (type === 'AAAA') {
      if (!/^[\da-f:.]+$/i.test(value) || !value.includes(':')) return false;
      try { return new URL('http://['+value+']/').hostname.startsWith('['); } catch { return false; }
    }
    return type === 'CNAME' ? value.length<=253 && hostname.test(value) : type==='TXT' && value.length>0;
  }
  customElements.define('cloudflare-dns-demo',CloudflareDns);
})();
