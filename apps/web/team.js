(() => {
  'use strict';
  const $ = (selector, root = document) => root.querySelector(selector);
  const root = $('#hsm-preview'), app = $('#team-app'), dialog = $('#team-dialog');
  const esc = value => String(value ?? '').replace(/[&<>"']/g, c => ({
    '&':'&amp;', '<':'&lt;', '>':'&gt;', '"':'&quot;', "'":'&#39;'
  }[c]));
  const icon = name => `<i data-lucide="${name}" aria-hidden="true"></i>`;
  const icons = () => window.lucide.createIcons({attrs:{width:16, height:16}});
  const brand = `<div class="team-brand"><span class="brand-mark">${icon('server')}</span>Home Server</div>`;
  const chip = (label, color = '') => `<span class="chip ${color}">${esc(label)}</span>`;
  const role = {owner:'소유자', operator:'운영자', viewer:'조회자'};
  const controlNames = {start:'시작', stop:'중지', restart:'재시작'};
  const clock = date => new Date(date).toLocaleString('ko-KR', {month:'short',day:'numeric',hour:'2-digit',minute:'2-digit'});
  const errorBox = '<p class="team-error" role="alert" hidden></p>';
  const button = (action, text, glyph, style = '') => `<button type="button" class="action ${style}" data-action="${action}">${glyph ? icon(glyph) : ''}${text}</button>`;
  const submit = text => `<button type="submit" class="action primary">${text}</button>`;
  const username = `<label>아이디<input name="name" required autocomplete="username" autocapitalize="none" spellcheck="false" maxlength="32" placeholder="아이디"></label>`;
  const password = (label, name, current) => `<label>${label}<input type="password" name="${name}" required ${current ? '' : 'minlength="12"'} autocomplete="${current ? 'current-password' : 'new-password'}"></label>`;
  const newPassword = password('새 비밀번호','password',false) + '<p class="field-tip">공백만 사용하는 비밀번호는 제외하고 12자 이상 입력하세요.</p>' + password('비밀번호 확인','repeat',false);
  const idGuide = '<p class="field-tip">영문 소문자나 숫자로 시작하는 3~32자입니다. 점, 하이픈, 밑줄도 사용할 수 있습니다.</p>';
  const avatar = name => `<span class="person-icon" aria-hidden="true">${esc(name[0].toUpperCase())}</span>`;
  const join = new URLSearchParams(location.hash.slice(1)).get('join');
  // 초대 코드를 주소 표시줄이나 방문 기록에 계속 남기지 않습니다.
  if (join) history.replaceState(null, '', location.pathname);
  let user, members = [], selected = '', page = 'servers', pending = false;
  let generation = 0, noticeTimer, poll, refresh = 0;

  function notice(text) {
    const box = $('#team-notice');
    box.textContent = text;
    box.hidden = false;
    clearTimeout(noticeTimer);
    noticeTimer = setTimeout(() => { box.hidden = true; }, 3800);
  }

  async function api(path, data) {
    const headers = {'X-HSM-Web':'1', 'Content-Type':'application/json'};
    if (user) headers['X-HSM-Account'] = user.id;
    const response = await fetch('/api/' + path, {
      method:data ? 'POST' : 'GET', headers, body:data ? JSON.stringify(data) : undefined,
      // WebKit은 no-referrer만 지정하면 같은 출처의 POST에도 Origin을 null로 보냅니다.
      mode:'same-origin', referrerPolicy:'same-origin', credentials:'same-origin', cache:'no-store', redirect:'error'
    });
    if (!response.headers.get('Content-Type')?.includes('application/json')) throw new Error('웹 계정 서버를 확인하세요.');
    const result = await response.json();
    if (!response.ok) {
      if (response.status === 401 && user) login('', result.error);
      throw Object.assign(new Error(result.error), {status:response.status});
    }
    return result;
  }

  function render(html) {
    generation++;
    clearTimeout(poll);
    if (dialog.open) dialog.close();
    app.innerHTML = html;
    app.removeAttribute('aria-busy');
    icons();
  }

  function gate(title, detail, body) {
    render(`<main class="team-gate"><section>${brand}<h1>${title}</h1><p class="muted">${detail}</p>${body}</section></main>`);
  }

  function login(name = '', message = '') {
    user = null;
    members = [];
    selected = '';
    gate('로그인', esc(message || '내 계정으로 공유받은 서버를 확인하세요.'),
      `<form data-form="login">${username}${password('비밀번호','password',true)}${errorBox}${submit('로그인')}</form>
       <div class="gate-note">${icon('mail')}처음이신가요? 소유자에게 받은 초대 링크를 열어 계정을 만드세요.</div>`);
    $('input[name=name]').value = name;
    if (name) $('input[name=password]').focus();
  }

  async function init() {
    try {
      user = await api('me');
      show('servers');
      if (join) notice('다른 계정의 초대는 로그아웃한 뒤 링크를 다시 열어 주세요.');
    } catch (err) {
      if (err.status !== 401) {
        gate('공유 콘솔 연결 필요', '계정과 초대는 Go 웹 서버에서 사용할 수 있습니다.',
          `<div class="gate-note">서버 관리자라면 저장소의 agent 폴더에서 실행하세요.</div>
           <code>go run ./cmd/web</code><p>기본 주소는 <code>http://127.0.0.1:8080</code>입니다. 첫 등록 링크는 실행할 때 안내되는 파일에서 확인하세요.</p>
           ${button('reload','다시 연결','refresh-cw')}`);
        return;
      }
      if (!join) return login();
      try {
        const invite = await api('registration/preview', {code:join});
        gate(invite.setup ? '소유자 계정 만들기' : '팀 초대 수락',
          invite.setup ? '처음 등록하는 계정이 구성원과 서버별 권한을 관리합니다.' : '공유 서버에 접속할 본인만의 비밀번호를 설정하세요.',
          `<form data-form="register">${username}${invite.setup ? idGuide : ''}${newPassword}${errorBox}${submit('계정 만들기')}</form>`);
        if (!invite.setup) {
          const field = $('input[name=name]');
          field.value = invite.name;
          field.readOnly = true;
        }
      } catch (err) {
        gate('링크를 확인해 주세요', esc(err.message),button('login','로그인으로 이동','arrow-right'));
      }
    }
  }

  function show(next) {
    page = next;
    const nav = (key, label, glyph) => `<button data-action="${key}" ${page===key?'aria-current="page"':''}>${icon(glyph)}${label}</button>`;
    render(`<header class="team-top"><div class="top-inner">${brand}
      <nav aria-label="콘솔">${nav('servers','공유 서버','layout-dashboard')}${user.owner ? nav('team','팀 관리','users') : ''}${nav('account','내 계정','user-round')}</nav>
      <div class="team-end"><button type="button" class="toggle-theme" data-action="theme" aria-label="테마 전환">${icon(dark()?'sun':'moon')}</button>
        <button data-action="account" class="account-name" aria-label="${esc(user.name)} 내 계정">${icon('circle-user-round')}<span>${esc(user.name)}</span></button>
        <button data-action="logout" title="로그아웃" aria-label="로그아웃">${icon('log-out')}</button></div>
      </div></header><main class="team-body" id="view"></main>`);
    if (next==='team') loadTeam();
    else if (next==='account') account();
    else servers();
    schedule();
  }

  function dark() {
    return root.dataset.theme ? root.dataset.theme === 'dark' : matchMedia('(prefers-color-scheme:dark)').matches;
  }

  function account() {
    $('#view').innerHTML = `<section class="account-page"><h1>내 계정</h1>
      <div class="who">${avatar(user.name)}<strong>${esc(user.name)}</strong>${chip(user.owner?'소유자':'구성원','relay')}</div>
      <h2>비밀번호 변경</h2><p class="muted">변경하면 모든 기기에서 로그아웃됩니다.</p>
      <form data-form="password">${password('현재 비밀번호','current',true)}${newPassword}${errorBox}${submit('비밀번호 변경')}</form></section>`;
  }

  function modal(title, inner) {
    if (dialog.open) dialog.close();
    dialog.innerHTML = `<header><h2 id="dialog-heading">${title}</h2>
      <button data-action="close" aria-label="닫기">${icon('x')}</button></header>${inner}`;
    icons();
    dialog.showModal();
  }

  function confirmAction(title, detail, apply) {
    modal(title, `<p class="muted">${detail}</p><form data-form="confirm">${errorBox}
      <footer>${button('close','취소')}${submit(title)}</footer></form>`);
    $('form',dialog).applyAction = apply;
    $('footer button',dialog).focus();
  }

  function grantLabels(person) {
    if (person.owner) return chip('모든 서버','relay');
    return user.servers.filter(s=>person.access[s.id]).map(s=>
      chip(s.name + ' · ' + role[person.access[s.id]], person.access[s.id]==='operator'?'relay':'')
    ).join('') || '<span class="muted">접근 권한 없음</span>';
  }

  function team() {
    const count = members.filter(m=>m.expires).length;
    const rows = members.filter(m=>Boolean(m.expires)===pending).map(m=>{
      const timedOut = m.expires*1000 < Date.now();
      const badge = m.expires ? chip(timedOut?'만료':'초대 대기',timedOut?'down':'warn') : m.owner ? chip('소유자','relay') : chip('구성원','up');
      const action = m.owner ? '<span class="muted">나</span>' : m.expires
        ? button('revoke',timedOut?'초대 삭제':'초대 취소','x')
        : button('edit','권한 관리','sliders-horizontal');
      return `<li data-person="${m.id}"><div class="who">${avatar(m.name)}<div><strong>${esc(m.name)}</strong>
        ${m.expires?`<small class="muted">${clock(m.expires*1000)} 만료</small>`:''}</div></div>
        <div>${badge}</div><div class="grant-list">${grantLabels(m)}</div><div class="end-cell">${action}</div></li>`;
    }).join('');
    $('#view').innerHTML = `<div class="page-head"><div><h1>팀 관리</h1><p class="muted">구성원을 초대하고 서버별 접근 권한을 관리하세요.</p></div>
      ${button('invite','구성원 초대','user-plus','primary')}</div>
      <div class="team-tabs"><button data-action="members" aria-pressed="${!pending}">구성원 <span>${members.length-count}</span></button>
       <button data-action="pending" aria-pressed="${pending}">초대 대기 <span>${count}</span></button></div>
      <section class="team-list" aria-label="${pending?'초대 대기':'구성원'}">
      ${rows ? `<div class="column-head" aria-hidden="true"><span>아이디</span><span>상태</span><span>공유 서버 · 권한</span><span>관리</span></div><ul>${rows}</ul>`
        : '<div class="team-empty">대기 중인 초대가 없습니다.</div>'}</section>
      <div class="team-tip">${icon('shield-check')}<p>조회자는 서버와 컨테이너 상태를 볼 수 있습니다. 운영자는 Docker 시작·중지·재시작도 할 수 있습니다.</p></div>`;
    icons();
  }

  async function loadTeam(quiet = false) {
    const id = generation;
    if (!quiet) $('#view').innerHTML = '<p class="muted">구성원을 불러오고 있습니다…</p>';
    try {
      const people = await api('team');
      if (id===generation && (!quiet || JSON.stringify(members)!==JSON.stringify(people))) { members=people; team(); }
    } catch(err) {
      if (id===generation && !quiet) $('#view').innerHTML = `<p>${esc(err.message)}</p>${button('team','다시 시도')}`;
    }
  }

  function editor(person) {
    const rows = user.servers.map(s=>`<fieldset><legend>${icon('server')}${esc(s.name)}</legend><div>
      ${['','viewer','operator'].map(key=>`<label><input type="radio" name="${s.id}" value="${key}" ${(person?.access[s.id]||'')===key?'checked':''}><span>${role[key]||'접근 불가'}</span></label>`).join('')}
      </div></fieldset>`).join('');
    const more = person ? `<div class="sensitive">${button('force','모든 기기 로그아웃','log-out')}${button('remove','구성원 삭제','user-minus','danger')}</div>` : '';
    modal(person ? '권한 관리' : '구성원 초대', `<form data-form="${person?'edit':'invite'}" data-person="${person?.id||''}">
       ${person?`<div class="who">${avatar(person.name)}<strong>${esc(person.name)}</strong></div>`:username + idGuide}
       <div class="permission-picker"><strong>서버별 권한</strong>
       ${rows || '<p>등록된 서버가 없습니다. 서버를 연결한 후 공유할 권한을 지정하세요. 그전에는 접근 권한이 부여되지 않습니다.</p>'}</div>
       <p class="muted">${person?'저장하면 다음 요청부터 반영됩니다.':'한 번만 사용할 수 있는 링크가 생성되며 24시간 뒤 만료됩니다.'}</p>
       ${more}${errorBox}<footer>${button('close','취소')}${submit(person?'변경 저장':'초대 링크 만들기')}</footer></form>`);
  }

  function servers() {
    if (!user.servers.some(s=>s.id===selected)) selected=user.servers[0]?.id || '';
    const options=user.servers.map(s=>`<button class="server-choice" data-action="pick" data-id="${s.id}" aria-pressed="${selected===s.id}">
      ${icon('server')}<span>${esc(s.name)}</span>${chip(role[s.role],s.role==='viewer'?'':'relay')}</button>`).join('');
    $('#view').innerHTML = `<div class="page-head"><div><h1>공유 서버</h1>
      <p class="muted">${user.servers.length}대 · ${user.owner?'팀 관리에서 구성원별로 서버를 공유하세요.':'권한이 있는 서버가 표시됩니다.'}</p></div>
      ${button('refresh','새로고침','refresh-cw')}</div>
      ${options ? `<div class="server-layout"><aside aria-label="내 서버">${options}</aside><section id="snapshot" aria-label="서버 상태">
        <div class="team-loading">상태를 불러오고 있습니다…</div></section></div>`
        : `<section class="team-empty">${icon('server')}<h2>표시할 서버가 없습니다.</h2>
          <p>${user.owner?'웹 서버 실행 시 에이전트 목록을 지정하세요.':'소유자에게 서버 접근 권한을 요청하세요.'}</p></section>`}`;
    icons();
    $('.server-choice[aria-pressed=true]')?.scrollIntoView({block:'nearest', inline:'nearest'});
    if(selected) loadSnapshot();
  }

  function metrics(m, server) {
    const sys=m.system, docker=m.docker;
    const percent=n=>Number.isFinite(n) ? n.toFixed(1)+'%' : '—';
    const gb=n=>Number.isFinite(n)?(n/2**30).toFixed(1)+' GiB':'—';
    const disk=sys.disks?.find(d=>d.mountpoint==='/') || sys.disks?.[0];
    const diskPct=disk?.totalBytes && disk?.usedBytes!=null ? disk.usedBytes/disk.totalBytes*100 : null;
    const stat=(title,glyph,note,n)=>`<div><span class="muted">${icon(glyph)}${title}</span>
      <strong>${percent(n)}</strong><progress aria-label="${title}" max="100" value="${Number.isFinite(n)?n:0}"></progress><small class="muted">${esc(note)}</small></div>`;
    const enabled=server.role!=='viewer'&&docker.controlEnabled;
    const rows=(docker.containers||[]).map(c=>{
      const running=c.state==='running';
      const actions=!enabled?'':(running?['restart','stop']:c.state==='exited'||c.state==='created'?['start']:[]).map(a=>
        `<button class="action" data-action="control" data-op="${a}" aria-label="${esc(c.name)} ${controlNames[a]}">${controlNames[a]}</button>`).join('');
      return `<li data-container="${esc(c.id)}" data-name="${esc(c.name)}"><div class="who">${icon('container')}
        <div><strong>${esc(c.name)}</strong><small class="muted">${esc(c.image)}</small></div></div>
        <div>${chip(running?'실행 중':c.state==='exited'?'정지':c.state,running?'up':'')}</div>
        <span class="usage">CPU ${percent(c.cpuPercent)} · ${gb(c.memoryBytes)}</span><div class="end-cell">${actions}</div></li>`;
    }).join('');
    return `<div class="server-head"><h2>${esc(server.name)}</h2>${chip('연결됨','up')}</div>
      <p class="muted">${esc(sys.operatingSystem||sys.hostname||'서버')} · ${esc(clock(m.collectedAt))} 기준</p>
      <div class="server-stats">
        ${stat('CPU','cpu',sys.cpu.logicalCores ? sys.cpu.logicalCores+' 코어':'',sys.cpu.usagePercent)}
        ${stat('메모리','memory-stick',gb(sys.memory.usedBytes)+' / '+gb(sys.memory.totalBytes),sys.memory.usagePercent)}
        ${stat('디스크','hard-drive',disk?gb(disk.usedBytes)+' / '+gb(disk.totalBytes):'정보 없음',diskPct)}
      </div><div class="server-head"><h2>Docker</h2><span class="muted">${docker.available?docker.runningContainers+' / '+docker.totalContainers+' 실행 중':'사용 불가'}</span></div>
      ${docker.available&&!enabled?`<p class="muted">${server.role==='viewer'?'조회 권한으로 보고 있습니다.':'에이전트의 제어 기능이 꺼져 있습니다.'}</p>`:''}
      <ul class="container-list">${rows||'<li>표시할 컨테이너가 없습니다.</li>'}</ul>`;
  }

  async function loadSnapshot() {
    const id = ++refresh, screen = generation;
    const server=user.servers.find(s=>s.id===selected);
    if(!server) return;
    const visible=()=>id===refresh&&generation===screen&&page==='servers'&&selected===server.id;
    try {
      const m=await api('servers/'+server.id+'/snapshot');
      if(!visible())return;
      const panel=$('#snapshot');
      const focused=document.activeElement;
      const container=focused.closest('[data-container]')?.dataset.container;
      panel.innerHTML=metrics(m,server);
      icons();
      if(container) {
        const replacement=[...panel.querySelectorAll('[data-op]')].find(b=>b.dataset.op===focused.dataset.op&&b.closest('li').dataset.container===container);
        replacement?.focus({preventScroll:true});
      }
    } catch(err) {
      if (visible()) $('#snapshot').innerHTML=`<div class="team-empty">${icon('unplug')}<h2>${esc(server.name)}</h2><p>${esc(err.message)}</p></div>`;
      icons();
    }
  }

  async function sync() {
    const screen=generation;
    clearTimeout(poll);
    if (!user) return;
    try {
      const now=await api('me');
      if (generation!==screen) return;
      if (JSON.stringify(now.servers)!==JSON.stringify(user.servers)) {
        user=now;
        show(page);
        notice('서버 접근 권한이 변경되었습니다.');
      } else if (page==='servers'&&!dialog.open) await loadSnapshot();
      else if (page==='team'&&!dialog.open) await loadTeam(true);
    } catch(err) {
      if (user) notice('연결을 확인하세요. 잠시 후 다시 시도합니다.');
    } finally {
      schedule();
    }
  }

  function schedule() {
    clearTimeout(poll);
    if (user&&!document.hidden) poll=setTimeout(sync,15000);
  }

  function showInvite(result) {
    modal('초대 링크가 준비되었습니다', `<p class="muted">${clock(result.expires*1000)}까지 한 번 사용할 수 있습니다. 초대할 사람에게만 전달하세요.</p>
      <label>초대 링크<input name="invite-url" readonly value="${esc(result.url)}"></label>
      <p class="muted">창을 닫으면 링크를 다시 볼 수 없습니다.</p>
      <footer>${button('close','완료')}${button('copy','링크 복사','copy','primary')}</footer>`);
  }

  async function handleForm(form) {
    const action=form.dataset.form;
    const data=Object.fromEntries(new FormData(form));
    if (data.repeat!=null&&data.repeat!==data.password) throw new Error('두 비밀번호가 일치하지 않습니다.');
    if (action==='login') {
      await api('login',data);
      user=await api('me');
      show('servers');
    } else if (action==='register') {
      const created=await api('registration',{name:data.name,password:data.password,code:join});
      login(created.name,'계정을 만들었습니다. 새 비밀번호로 로그인하세요.');
    } else if (action==='password') {
      await api('password',{current:data.current,password:data.password});
      login(user.name,'비밀번호를 변경했습니다. 다시 로그인하세요.');
    } else if (action==='invite'||action==='edit') {
      const access={};
      for (const s of user.servers) if(data[s.id]) access[s.id]=data[s.id];
      if(action==='invite') {
        if(user.servers.length && !Object.keys(access).length) throw new Error('공유할 서버에서 조회자 또는 운영자를 선택하세요.');
        const result=await api('invites',{name:data.name,access});
        pending=true;
        showInvite(result);
      } else {
        await api('members/'+form.dataset.person+'/access',{access});
        dialog.close();
        notice('권한을 저장했습니다.');
      }
      await loadTeam();
    } else if(action==='confirm') {
      await form.applyAction();
    }
  }

  root.addEventListener('submit', async e=>{
    e.preventDefault();
    const form=e.target, error=$('.team-error',form);
    if(form.inert)return;
    error.hidden=true;
    form.inert=true;
    try { await handleForm(form); }
    catch(err) {
      error.textContent=err.message;
      error.hidden=false;
      error.scrollIntoView({block:'nearest'});
    } finally { form.inert=false; }
  });

  root.addEventListener('click',async e=>{
    const btn=e.target.closest('button[data-action]');
    if(!btn)return;
    const a=btn.dataset.action;
    const id=Number(btn.closest('[data-person]')?.dataset.person);
    const person=members.find(m=>m.id===id);
    try {
      if (a==='theme') {
        root.dataset.theme=dark()?'light':'dark';
        btn.innerHTML=icon(dark()?'sun':'moon');
        icons();
      } else if(a==='logout') {
        await api('logout',{});
        login();
      } else if(a==='login') login();
      else if(a==='reload') location.reload();
      else if(a==='close'&&!$('form[inert]',dialog)) dialog.close();
      else if(['servers','team','account'].includes(a)) show(a);
      else if(a==='pick') { selected=btn.dataset.id; servers(); }
      else if(a==='refresh') await sync();
      else if(a==='pending'||a==='members'){pending=a==='pending';team();}
      else if(a==='invite')editor();
      else if(a==='edit')editor(person);
      else if(a==='copy') {
        const field=$('input[name=invite-url]');
        try { await navigator.clipboard.writeText(field.value);btn.textContent='복사 완료'; }
        catch{field.select();btn.textContent='직접 복사해 주세요';}
      } else if(person&&['remove','force','revoke'].includes(a)) {
        const [title,detail,operation]={
          remove:['구성원 삭제','계정 및 모든 서버 접근 권한이 삭제됩니다.','remove'],
          force:['강제 로그아웃','모든 기기에서 로그아웃됩니다. 기존 비밀번호로 다시 접속할 수 있습니다.','logout'],
          revoke:['초대 취소','기존 초대 링크를 더 이상 사용할 수 없습니다.','revoke']
        }[a];
        confirmAction(title,`<strong>${esc(person.name)}</strong> · ${detail}`,async()=>{
          await api('members/'+id+'/'+operation,{});
          dialog.close();
          await loadTeam();
          notice('처리했습니다.');
        });
      } else if(a==='control') {
        const {container,name}=btn.closest('li').dataset;
        const op=btn.dataset.op, server=user.servers.find(s=>s.id===selected);
        confirmAction('컨테이너 '+controlNames[op],`${esc(server.name)}의 <strong>${esc(name)}</strong> 컨테이너를 ${controlNames[op]}할까요?`,async()=>{
          await api(`servers/${server.id}/containers/${container}/${op}`,{});
          dialog.close();
          notice(name+' · '+controlNames[op]+' 완료');
          await loadSnapshot();
        });
      }
    } catch(err) { notice(err.message); }
  });

  dialog.addEventListener('close',()=>{ if(!dialog.open) dialog.replaceChildren(); });
  dialog.addEventListener('cancel',e=>{if($('form[inert]',dialog))e.preventDefault();});
  document.addEventListener('visibilitychange',()=>{ if(document.hidden)clearTimeout(poll);else if(user)sync(); });
  window.addEventListener('pageshow',e=>{if(e.persisted)location.reload();});
  init();
})();
