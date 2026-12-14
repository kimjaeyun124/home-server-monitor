(() => {
  const root = document.getElementById('hsm-preview');
  const workspace = document.getElementById('hsm-workspace');
  const dialog = document.getElementById('hsm-dialog');
  const notice = document.getElementById('hsm-notice');
  const initialGuests = [
    { id:'101', name:'home-assistant', kind:'VM', host:'pve-01', run:true, cpu:12, used:2.1, memory:4, cores:2, disk:32, ip:'192.168.0.31', os:'Home Assistant OS 14.0' },
    { id:'103', name:'media', kind:'LXC', host:'pve-01', run:true, cpu:41, used:3.4, memory:4, cores:4, disk:64, ip:'192.168.0.33', os:'Debian 12' },
    { id:'102', name:'ubuntu-services', kind:'VM', host:'pve-02', run:true, cpu:22, used:5.1, memory:8, cores:4, disk:120, ip:'192.168.0.42', os:'Ubuntu 24.04.1 LTS', backupIssue:true }
  ];
  const initialContainers = [
    ['c1','immich-server','ghcr.io/immich-app/immich-server:v1.122',11.4,1.4,'2283'],
    ['c2','nextcloud','nextcloud:30-apache',3.1,.612,'8080'],
    ['c3','immich-postgres','tensorchord/pgvecto-rs:pg16',.8,.31,'—'],
    ['c5','vaultwarden','vaultwarden/server:1.32',.1,.048,'8222'],
    ['c6','uptime-kuma','louislam/uptime-kuma:1',.6,.096,'3001'],
    ['c4','old-redis','redis:6-alpine',0,0,'—']
  ].map(([id,name,host,cpu,memory,port]) => ({id,name,host,cpu,memory,port,kind:'Docker',run:id !== 'c4',restarts:id === 'c1' ? 2 : 0}));
  const defaultNodes = [
    { name:'pve-01', address:'192.168.0.11', cpu:34, memory:'21.4 / 32 GiB', uptime:'18일 4시간', route:'로컬 네트워크' },
    { name:'pve-02', address:'100.82.14.6', cpu:18, memory:'9.8 / 16 GiB', uptime:'6일 2시간', route:'외부 중계' }
  ];
  const navigationEntries = {
    overview:['개요','layout-dashboard'],
    guests:['VM·LXC','panels-top-left'], 'pve-nodes':['노드','server-cog'], 'pve-cluster':['클러스터','network'], 'pve-backups':['백업·복구','archive'],
    system:['시스템','cpu'], services:['서비스','server'], docker:['Docker','boxes'], ssh:['SSH','terminal'], power:['전원','power'],
    'pve-storage':['스토리지','hard-drive'], storage:['스토리지','hard-drive'], 'pve-network':['네트워크·방화벽','router'],
    dns:['도메인·DNS','globe'], mail:['메일','mail'], database:['데이터베이스','database'],
    alerts:['알림','bell'], monitoring:['모니터링·알림','activity'], automation:['AI·자동화','workflow'], tasks:['작업 기록','list-checks'],
    'pve-access':['사용자·권한','key-round'], security:['보안·감사','shield-check'], connection:['연결','cable'], settings:['설정','settings']
  };
  const serviceSamples = {
    pve: [['pveproxy','Proxmox API','up'],['pvedaemon','작업 실행','up'],['pvestatd','리소스 수집','up'],['pve-cluster','클러스터 구성','up']],
    ubuntu: [['nginx','리버스 프록시','up'],['docker','컨테이너 엔진','up'],['ssh','OpenSSH · 키 인증','up'],['smbd','파일 공유 · /mnt/data','up'],['relay-agent','외부 중계 연결','up'],['fail2ban','반복 로그인 차단','up'],['unattended-upgrades','예약된 보안 업데이트','off']],
    base: [['OpenSSH','원격 접속','up'],['systemd-journald','시스템 로그','up'],['systemd-timesyncd','시간 동기화','up']]
  };
  const createServer = ({ id, kind, name, address, docker = false, guest = false }) => ({
    id, kind, name, address, docker, guest, route:'lan', backupFree:2.1, down: false, stoppedNodes: [],
    nodes: kind === 'pve' ? defaultNodes.map((node) => ({ ...node })) : [],
    records: (kind === 'pve' ? initialGuests : docker ? initialContainers : []).map((entry) => ({
      ...entry, bridge:'vmbr0', media:'', cloudInit:'', snapshots: [{ name: '업데이트 전', date: '12. 05. 21:10' }], backups: [{ name: '정기 백업', date: entry.backupIssue ? '어제 03:00' : '오늘 03:00' }]
    })),
    cleanup: [{id:'a',containerId:'c4',name:'old-redis',type:'중지된 컨테이너',size:.1},{id:'b',name:'미사용 이미지',type:'이미지 6개',size:3.6},{id:'c',name:'빌드 캐시',type:'미사용 캐시',size:1.2}],
    tasks: kind === 'pve' ? [
      { label:'LXC 103 백업', detail:'pve-01 · nas-backup', time:'03:05', node:'pve-01' },
      { label:'VM 102 백업 실패', detail:'pve-02 · 저장 공간 부족', time:'03:00', node:'pve-02', failed:true },
      { label:'VM 101 백업', detail:'pve-01 · nas-backup', time:'03:00', node:'pve-01' }
    ] : [{ label:'서비스 점검', detail:'시스템 및 네트워크', time:'10:40' },{label:'설정 백업',detail:'로컬 저장소',time:'03:00'}],
    services: (kind === 'pve' ? serviceSamples.pve : docker ? serviceSamples.ubuntu : serviceSamples.base).map(([name, detail, status]) => ({ name, detail, status })),
    alerts: kind === 'pve' ? [{ title: '백업 실패', detail: 'VM 102 · nas-backup · 03:00', tone: 'down', read: false }] : [{ title: '디스크 사용률 87%', detail: '/mnt/data · 3.13 / 3.6 TB', tone: 'warn', read: false }, { title: '서비스 점검 완료', detail: '10:40', tone: 'up', read: false }],
    dns: [{ name: 'home.example.net', type: 'A', value: '192.0.2.24', ttl: 300 }, { name: 'mail.example.net', type: 'A', value: '192.0.2.25', ttl: 300 }, { name: 'example.net', type: 'MX', value: '10 mail.example.net', ttl: 600 }],
    databases: [{ name: 'immich', engine: 'PostgreSQL', detail: '2.8 GB' }, { name: 'monitor', engine: 'SQLite', detail: '140 MB' }],
    mailQueue: 2,
    rules: [{ name: 'CPU 사용률 경고', trigger: 'CPU 85% 초과 · 5분', active: true }, { name: '일일 디스크 점검', trigger: '매일 09:00', active: false }],
    thresholds: { cpu: 85, disk: 90 }, settings: { interval: '10', alerts: true },
    updated: '11:00'
  });
  const servers = [
    createServer({ id: 'pve', kind: 'pve', name: 'home-cluster', address: 'pve-01.local' }),
    createServer({ id: 'vm', kind: 'ubuntu', name: 'Ubuntu 서비스', address: 'ubuntu-services.local', docker: true, guest: true }),
    createServer({ id: 'ubuntu', kind: 'ubuntu', name:'ubuntu-home', address:'192.168.0.20', docker: true })
  ];
  const demoCluster = servers.find((server) => server.id === 'pve');
  demoCluster.records.find((vm) => vm.id === '101').dockerHost = {
    records:[
      {id:'c1',kind:'Docker',name:'homeassistant',host:'ghcr.io/home-assistant/home-assistant:stable',run:true,cpu:4.2,memory:.54,port:'8123'},
      {id:'c2',kind:'Docker',name:'hassio_supervisor',host:'ghcr.io/home-assistant/amd64-hassio-supervisor:stable',run:true,cpu:.6,memory:.12,port:'—'},
      {id:'c3',kind:'Docker',name:'hassio_dns',host:'ghcr.io/home-assistant/amd64-hassio-dns:latest',run:true,cpu:.1,memory:.03,port:'—'}
    ]
  };
  demoCluster.records.find((vm) => vm.id === '102').dockerHost = servers.find((server) => server.id === 'vm');
  const parameters = new URLSearchParams(location.search);
  if (parameters.get('proxmox') === '0') servers.splice(0,2);
  const ubuntu = servers.find((item) => item.id === 'ubuntu');
  if (['offline','relay'].includes(parameters.get('ubuntuConn'))) ubuntu.route = parameters.get('ubuntuConn');
  const appearanceKey = 'home-server-console.appearance.v1';
  const defaultAppearance = {theme:'light',density:'standard',issues:true,resources:true,recent:true};
  const appearance = {...defaultAppearance};
  try {
    const saved = JSON.parse(localStorage.getItem(appearanceKey));
    if (['light','dark','system'].includes(saved?.theme)) appearance.theme = saved.theme;
    if (['standard','compact'].includes(saved?.density)) appearance.density = saved.density;
    for (const key of ['issues','resources','recent']) {
      if (typeof saved?.[key] === 'boolean') appearance[key] = saved[key];
    }
  } catch { /* Embedded previews can block browser storage. */ }
  const state = { serverId: servers[0].id, page: 'overview', range: '1h', filter: 'all', recordId: null, detail: 'summary', sidebarView: 'resources', nodeName: null };
  const collapsedNodes = new Set();
  const expandedDocker = new WeakSet();
  const historicalSamples = {
    '1h': [15,20,18,25,21,30,27,20,17,25,39,37,29,34,22,25,19,18,26,32,25,31,47,41,35,29,36,29,28],
    '6h': [22,25,36,28,32,39,56,46,38,40,26,28,31,23,18,20,26,35,29,37,43,49,37,35,26,28],
    '24h': [12,14,10,14,17,22,29,52,46,36,29,23,30,37,41,43,48,58,51,34,28,24,19,22,26,35,28]
  };
  const getServer = () => servers.find((entry) => entry.id === state.serverId);
  const getRecord = () => getServer().records.find((entry) => entry.id === state.recordId);
  const nodeKey = (server, name) => `${server.id}/${name}`;
  const escapeHTML = (value) => String(value ?? '').replace(/[&<>"']/g, (char) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[char]);
  const icon = (name) => `<i data-lucide="${name}" aria-hidden="true"></i>`;
  const stateIcons = {up:'circle-check',warn:'circle-alert',down:'circle-x',off:'circle-pause',relay:'globe'};
  const chip = (text, tone = '', graphic = '') => `<span class="chip ${tone}">${icon(graphic || stateIcons[tone] || 'info')}${escapeHTML(text)}</span>`;
  const hostTypes = {
    ubuntu:'Ubuntu Server', 'ubuntu-desktop':'Ubuntu Desktop', linux:'기타 Linux',
    ssh:'일반 SSH 컴퓨터', pve:'Proxmox VE'
  };
  const serverKind = (server) => server.kind === 'ubuntu' ? `Ubuntu Server · ${server.guest ? 'VM 102' : '독립 호스트'}` : hostTypes[server.kind];
  const allNodesOff = (server) => server.nodes.length > 0 && server.nodes.every((node) => server.stoppedNodes.includes(node.name));
  const hostPowerDisabled = (server) => server.down || server.route === 'offline' ? 'disabled' : '';
  function hostPowerButton(server,index) {
    const node = server.nodes[index];
    return `<button type="button" class="action" data-open="power" ${node ? `data-entry="${index}"` : ''} ${hostPowerDisabled(server)}>${icon('power')}${node ? escapeHTML(node.name)+' 전원' : '물리 서버 전원'}</button>`;
  }
  function shutdownButton(server,index) {
    const cluster = server.kind === 'pve';
    const node = server.nodes[index];
    const wholeCluster = cluster && !node;
    const off = node ? server.stoppedNodes.includes(node.name) : wholeCluster ? allNodesOff(server) : server.down;
    if (off) return '';
    const label = wholeCluster && server.nodes.length > 1 ? '전체 끄기' : '컴퓨터 끄기';
    return `<button type="button" class="action" data-open="shutdown" ${node ? `data-entry="${index}"` : ''} ${cluster ? hostPowerDisabled(server) : disabled()}>${icon('power-off')}${label}</button>`;
  }
  const routeInfo = () => {
    const server = getServer();
    const owner = vmOwnerOf(server);
    if (server.down || server.route === 'offline' || allNodesOff(server) || (owner && dockerUnavailable(owner.cluster,owner.vm))) return { text: '오프라인', tone: 'down', icon: 'unplug', delay: '—' };
    if (getServer().route === 'relay') return { text: '외부 중계', tone: 'relay', icon: 'globe', delay: '42 ms' };
    return { text: '로컬 네트워크', tone: 'up', icon: 'wifi', delay: '3 ms' };
  };
  const available = () => routeInfo().tone !== 'down';
  const disabled = () => available() ? '' : 'disabled';
  const kindIcon = (record) => ({VM:'monitor',LXC:'box',Docker:'container'})[record.kind] || 'box';
  const pageAction = (page, label) => `<button type="button" class="text-button" data-page="${page}">${label}</button>`;
  const statusLabel = (label,tone,graphic) => `<span class="status-label ${tone}">${icon(graphic || stateIcons[tone] || 'circle-minus')}<span>${escapeHTML(label)}</span></span>`;
  const action = (command, label, graphic, style = '', lock = false) => `<button type="button" class="action ${style}" data-open="${command}" ${lock ? disabled() : ''}>${graphic ? icon(graphic) : ''}${label}</button>`;
  const refreshIcons = () => globalThis.lucide?.createIcons({ attrs: { width: 16, height: 16 } });
  function managementSections(server) {
    if (server.kind === 'ssh') return [
      {label:'',items:['overview']}, {label:'컴퓨터 관리',items:['ssh',...(server.docker ? ['docker'] : []),'connection','power','tasks','settings']}
    ];
    const pve = server.kind === 'pve';
    return [
      { label:'', items:['overview'] },
      ...(pve ? [{label:'Proxmox',items:['pve-cluster','pve-storage','pve-network','pve-backups','pve-access']}] : []),
      {label:'운영',items:['monitoring','tasks','dns','mail','database','security','automation','settings']},
      {label:'서버 도구',items:[...(pve ? ['pve-nodes','guests'] : ['storage','ssh']),'system','services',...(server.docker ? ['docker'] : []),'alerts','connection','power']}
    ];
  }

  function activeNavigationPage(server) {
    if (state.page === 'cloudflare') return 'dns';
    if (state.page === 'detail') return server.kind === 'pve' ? 'guests' : 'docker';
    if (state.page === 'cleanup') return 'docker';
    if (state.page === 'pve-shell' || state.page === 'pve-node') return 'pve-nodes';
    return state.page;
  }

  function navigationTarget(page) {
    return page === 'power' ? `data-open="power" ${getServer().kind === 'pve' ? hostPowerDisabled(getServer()) : disabled()}` : `data-page="${page}"`;
  }

  function spacedTitle(title) {
    return escapeHTML(title).replaceAll('·','<span class="title-separator">·</span>');
  }

  function navButton(server,page) {
    const [label,graphic] = navigationEntries[page];
    const active = activeNavigationPage(server) === page;
    const unread = page === 'alerts' ? server.alerts.filter((item) => !item.read).length : 0;
    return `<button type="button" class="nav-button" ${navigationTarget(page)} ${active ? 'aria-current="page"' : ''}>${icon(graphic)}<span>${spacedTitle(label)}</span>${unread ? `<span class="nav-count" aria-label="미확인 ${unread}건">${unread}</span>` : ''}</button>`;
  }

  function sectionNavigation(server, includeOverview = true) {
    return managementSections(server).filter((section) => includeOverview || section.label).map(({label,items}) =>
      `<section class="nav-section" aria-label="${label || '개요'}">${label ? `<h2>${label}</h2>` : ''}<div class="section-links">${items.map((page) => navButton(server,page)).join('')}</div></section>`).join('');
  }

  function compactNavigation(server) {
    const page = activeNavigationPage(server);
    const resourcePage = ['guests','docker','pve-nodes'].includes(page);
    const monitoring = server.kind !== 'ssh';
    const items = [
      ['개요','layout-dashboard','data-page="overview"',page === 'overview'],
      ['리소스','network','data-open="resource-menu"',resourcePage],
      ...(monitoring ? [['모니터링','activity','data-page="monitoring"',page === 'monitoring']] : []),
      ['관리','sliders-horizontal','data-open="management-menu"',!resourcePage && !['overview','monitoring'].includes(page)],
      ...(servers.length > 1 ? [['서버 전환','arrow-left-right','data-open="switch-server"',false]] : [])
    ];
    return items.map(([label,graphic,target,current]) => `<button type="button" class="nav-button" ${target} ${target.startsWith('data-open') ? 'aria-haspopup="dialog"' : ''} ${current ? 'aria-current="location"' : ''}>${icon(graphic)}<span>${label}</span></button>`).join('');
  }

  function header(title, subtitle, actions = '', back = null) {
    const server = getServer();
    const current = activeNavigationPage(server);
    const section = managementSections(server).find(({items}) => items.includes(current));
    const location = back ? pageAction(back.page,back.label) : section?.label ? `<span>${section.label}</span>` : '';
    const context = location ? `<span class="context-divider" aria-hidden="true">/</span>${location}` : '';
    return `<header class="page-head"><div><small class="page-context"><span>${escapeHTML(server.name)}</span>${context}</small><h1>${spacedTitle(title)}</h1>${subtitle ? `<p>${escapeHTML(subtitle)}</p>` : ''}</div>${actions ? `<div class="title-actions">${actions}</div>` : ''}</header>`;
  }

  function stat(label, amount, hint, graphic) {
    return `<div class="stat"><span class="stat-label">${icon(graphic)}${label}</span><strong class="numeric">${amount}</strong><small>${hint}</small></div>`;
  }

  function overviewMetric(label, reading, hint, history = null, tone = '') {
    const [amount,...units] = reading.split(' ');
    const unit = units.join(' ');
    const spark = history ? `<svg class="spark" aria-hidden="true" viewBox="0 0 96 24" preserveAspectRatio="none"><polyline points="${history.map((n,i) => `${i*96/(history.length-1)},${(100-n)*.24}`).join(' ')}"/></svg>` : '';
    return `<div class="metric-card ${tone}">
      <dt>${label}</dt>
      <dd class="metric-value numeric"><strong>${amount}</strong><span>${unit}</span></dd>
      <dd class="metric-foot">${hint}</dd>${spark}
    </div>`;
  }

  function resourceUsage(server) {
    const pve = server.kind === 'pve';
    return {
      cpu: pve ? 26 : 23,
      cores: pve ? 24 : 4,
      memory: pve ? { percent:65, used:'31.2 GiB', total:'48 GiB' } : { percent:39, used:'6.2 GiB', total:'16 GiB' },
      storage: pve ? { percent:48, used:'580 GB', total:'1.2 TB' } : { percent:25, used:'128 GB', total:'512 GB' },
      incoming: pve ? '12.8 MB/s' : '8.6 MB/s'
    };
  }

  function chart(server) {
    const samples = chartSamples(server);
    const width = 440;
    const height = 114;
    const points = (measure) => samples.map((sample, index) => `${((index / (samples.length - 1)) * width).toFixed(1)},${pointY(sample[measure],height)}`);
    const coordinates = points('cpu');
    const memoryLine = points('memory').join(' ');
    const [lastX, lastY] = coordinates.at(-1).split(',');
    const latest = samples.at(-1);
    const labels = chartTimes(samples);
    return `<section class="panel chart-panel"><div class="panel-head"><h2>리소스 사용 추이</h2><div class="segment" role="group" aria-label="기록 기간">${[['1h','1시간'],['6h','6시간'],['24h','24시간']].map(([value, label]) => `<button type="button" data-range="${value}" aria-pressed="${state.range === value}">${label}</button>`).join('')}</div></div>
      <div class="chart-reading"><span><i aria-hidden="true"></i>CPU <strong data-reading-cpu>${latest.cpu}%</strong></span><span><i aria-hidden="true"></i>메모리 <strong data-reading-memory>${latest.memory}%</strong></span><span class="chart-reading-time" data-reading-time hidden>${latest.time}</span><button type="button" class="text-button" data-chart-release hidden>고정 해제</button></div>
      <div class="chart-area"><div class="chart-axis" aria-hidden="true"><span>100%</span><span>50%</span><span>0%</span></div>
        <div class="chart-plot"><svg class="chart-graph" tabindex="0" viewBox="0 0 ${width} ${height}" preserveAspectRatio="none" role="slider" aria-label="리소스 측정 지점" aria-valuemin="1" aria-valuemax="${samples.length}" aria-valuenow="${samples.length}" aria-valuetext="${latest.time}, CPU ${latest.cpu}%, 메모리 ${latest.memory}%">
          <defs><linearGradient id="hsm-area" x2="0" y2="1"><stop offset="0%" stop-color="currentColor" stop-opacity=".17"/><stop offset="100%" stop-color="currentColor" stop-opacity=".025"/></linearGradient></defs>
          ${[1,29,57,85,113].map((y) => `<line class="grid-line" x1="0" x2="${width}" y1="${y}" y2="${y}"/>`).join('')}
          <polygon fill="url(#hsm-area)" points="0,${height} ${coordinates.join(' ')} ${width},${height}"/>
          <polyline fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round" stroke-linecap="round" vector-effect="non-scaling-stroke" points="${coordinates.join(' ')}"/>
          <polyline fill="none" style="stroke:var(--hsm-memory)" stroke-width="1.8" stroke-dasharray="6 4" vector-effect="non-scaling-stroke" points="${memoryLine}"/>
          <line class="chart-cursor" y1="0" y2="${height}" hidden/><circle class="chart-point" cx="${lastX}" cy="${lastY}" r="3" fill="currentColor"/>
        </svg><div class="chart-tooltip" aria-hidden="true" hidden><strong data-tip-time></strong><span>CPU <b data-tip-cpu></b></span><span>메모리 <b data-tip-memory></b></span></div></div></div>
      <div class="chart-time" aria-hidden="true">${labels.map((label) => `<span>${label}</span>`).join('')}</div>
    </section>`;
  }

  function chartTimes(samples) {
    return [samples[0],samples[Math.floor(samples.length / 2)],samples.at(-1)].map((sample) => sample.time);
  }

  function chartSamples(server) {
    const samples = historicalSamples[state.range];
    const duration = { '1h':60, '6h':360, '24h':1440 }[state.range];
    const [hours,minutes] = server.updated.split(':').map(Number);
    const end = hours * 60 + minutes;
    const usage = resourceUsage(server);
    const memory = usage.memory.percent;
    const fluctuation = [0,-1,-1,0,1,1,0];
    return samples.map((cpu,index) => {
      const time = end - Math.round((1 - index / (samples.length - 1)) * duration);
      const withinDay = (time + 1440) % 1440;
      const hour = String(Math.floor(withinDay / 60)).padStart(2,'0');
      const minute = String(withinDay % 60).padStart(2,'0');
      return { cpu: cpu + usage.cpu - samples.at(-1), memory: memory + (index === samples.length - 1 ? 0 : fluctuation[index % fluctuation.length]), time: `${time < 0 ? '어제 ' : ''}${hour}:${minute}` };
    });
  }

  function pointY(percentage,height) {
    return (height * (1 - percentage / 100)).toFixed(1);
  }

  function bindChart(panel,server) {
    const graph = panel.querySelector('.chart-graph');
    const cursor = graph.querySelector('.chart-cursor');
    const point = graph.querySelector('.chart-point');
    const tip = panel.querySelector('.chart-tooltip');
    const time = panel.querySelector('[data-reading-time]');
    const release = panel.querySelector('[data-chart-release]');
    let samples = chartSamples(server);
    let index = samples.length - 1;
    let pinned = false;

    function show(next,anchorX,anchorY,visible = true) {
      index = next;
      const sample = samples[index];
      const fraction = index / (samples.length - 1);
      const frame = graph.viewBox.baseVal;
      const x = fraction * frame.width;
      cursor.setAttribute('x1',x);
      cursor.setAttribute('x2',x);
      cursor.toggleAttribute('hidden',!visible);
      point.setAttribute('cx',x);
      point.setAttribute('cy',pointY(sample.cpu,frame.height));
      time.hidden = !visible;
      time.textContent = sample.time;
      release.hidden = !pinned;
      panel.querySelector('[data-reading-cpu]').textContent = `${sample.cpu}%`;
      panel.querySelector('[data-reading-memory]').textContent = `${sample.memory}%`;
      graph.setAttribute('aria-valuenow',index+1);
      graph.setAttribute('aria-valuetext',`${sample.time}, CPU ${sample.cpu}%, 메모리 ${sample.memory}%`);
      tip.hidden = !visible;
      if (!visible) return;
      tip.querySelector('[data-tip-time]').textContent = sample.time;
      tip.querySelector('[data-tip-cpu]').textContent = `${sample.cpu}%`;
      tip.querySelector('[data-tip-memory]').textContent = `${sample.memory}%`;
      tip.style.setProperty('--tip-x',`${100*(anchorX ?? fraction)}%`);
      const y = anchorY ?? 1-sample.cpu/100;
      tip.style.setProperty('--tip-y',`${100*y}%`);
      const rect = graph.getBoundingClientRect();
      tip.classList.toggle('below',rect.top+rect.height*y < tip.offsetHeight+12);
    }

    function sync() {
      if (pinned) return;
      samples = chartSamples(server);
      const times = chartTimes(samples);
      panel.querySelectorAll('.chart-time span').forEach((span,i) => { span.textContent = times[i]; });
      if (tip.hidden) show(samples.length-1,null,null,false);
      else {
        time.textContent = tip.querySelector('[data-tip-time]').textContent = samples[index].time;
        graph.setAttribute('aria-valuetext',`${samples[index].time}, CPU ${samples[index].cpu}%, 메모리 ${samples[index].memory}%`);
      }
    }

    function clear() {
      pinned = false;
      tip.hidden = true;
      sync();
    }

    function inspect(event,lock) {
      const rect = graph.getBoundingClientRect();
      if (!rect.width || !rect.height) return;
      const x = Math.max(0,Math.min(1,(event.clientX-rect.left)/rect.width));
      const y = Math.max(0,Math.min(1,(event.clientY-rect.top)/rect.height));
      const next = Math.round(x*(samples.length-1));
      if (lock && pinned && next === index) { clear(); return; }
      if (lock) pinned = true;
      show(next,pinned ? null : x,y);
    }
    graph.addEventListener('pointermove',(event) => { if (!pinned && event.pointerType !== 'touch') inspect(event,false); });
    graph.addEventListener('pointerleave',() => { if (!pinned) clear(); });
    graph.addEventListener('click',(event) => inspect(event,true));
    graph.addEventListener('blur',() => { if (!pinned) clear(); });
    graph.addEventListener('keydown',(event) => {
      const last = samples.length-1;
      const keys = {ArrowLeft:Math.max(0,index-1),ArrowRight:Math.min(last,index+1),Home:0,End:last};
      if (Object.hasOwn(keys,event.key)) { event.preventDefault(); show(keys[event.key]); }
      else if (event.key === 'Enter' || event.key === ' ') {
        event.preventDefault();
        if (pinned) clear();
        else { pinned = true; show(index); }
      } else if (event.key === 'Escape') clear();
    });
    release.addEventListener('click',() => { clear(); graph.focus({preventScroll:true}); });
    return sync;
  }

  function nodesView(server) {
    const nodes = server.nodes;
    const online = nodes.length - server.stoppedNodes.length;
    return server.kind === 'pve'
      ? `<section class="panel overview-nodes"><div class="panel-head"><h2>클러스터 노드</h2></div><div class="node-list">${nodes.map((node) => {
        const stopped = server.stoppedNodes.includes(node.name);
        return `<div class="node-row"><span class="server-icon">${icon('server')}</span><div><div class="node-summary"><button type="button" class="text-button" data-node="${escapeHTML(node.name)}">${escapeHTML(node.name)}</button><small class="numeric muted">${stopped ? '종료됨' : `CPU ${node.cpu}%`}</small></div>${stopped ? '' : `<small class="muted numeric">RAM ${node.memory}</small>`}</div></div>`;
      }).join('')}</div><div class="node-footer">${chip(`${online} / ${nodes.length} 온라인`,online === nodes.length ? 'up' : 'warn')}${pageAction('pve-nodes','노드 관리')}</div></section>`
      : panel('서버 정보',row('가동 시간','최근 부팅 이후',value('7일 2시간'))
        + row('스왑','현재 사용량',value('0 B / 8 GB'))
        + (server.docker ? row('컨테이너','실행 중',value(`${server.records.filter((record) => record.run).length} / ${server.records.length}`)) : row('스토리지','마운트된 볼륨',value('2개'))));
  }

  function recordStatus(server, record) {
    if (record.template) return ['템플릿',''];
    if (server.kind === 'pve' && server.stoppedNodes.includes(record.host)) return ['노드 종료','down'];
    if (record.paused) return ['일시 중지','warn'];
    return record.run ? ['실행 중','up'] : ['정지',''];
  }

  function guestHealth(server, record) {
    const status = recordStatus(server,record);
    if (status[1] === 'down') return status;
    if (record.backupIssue) return ['백업 실패','down','archive-x'];
    if (status[1] === 'up' && record.used / record.memory >= .85) return [`메모리 ${Math.round(record.used / record.memory*100)}%`,'warn','memory-stick'];
    if (status[1] === 'up' && record.restarts) return [`재시작 ${record.restarts}회`,'warn','rotate-ccw'];
    return status;
  }

  function issuesFor(server) {
    if (server.down || server.route === 'offline') return [{tone:'down',graphic:'unplug',title:`${server.name} 오프라인`,note:'마지막 수신 이후 연결이 끊겼습니다.',target:'data-page="connection"',link:'연결 보기'}];
    if (server.kind === 'pve') {
      const issues = [];
      for (const record of server.records) {
        const [label,tone,graphic] = guestHealth(server,record);
        if (tone !== 'down' && tone !== 'warn') continue;
        const backupAlert = graphic === 'archive-x';
        issues.push({tone,graphic,title:`${label} · ${record.kind} ${record.id} ${record.name}`,note:backupAlert ? '오늘 03:00 · nas-backup 공간 부족' : (graphic === 'memory-stick' ? `${record.host} · ${record.used} / ${record.memory} GiB 사용` : record.host),
          target:backupAlert ? 'data-open="failure-log"' : `data-record="${escapeHTML(record.id)}"`,link:backupAlert ? '원인 보기' : '게스트 열기',node:record.host,record:record.id});
      }
      return issues.sort((a,b) => Number(b.tone === 'down') - Number(a.tone === 'down'));
    }
    if (server.id !== 'ubuntu') return [];
    const issues = [{tone:'warn',graphic:'hard-drive',title:'디스크 87% · /mnt/data',note:'데이터 볼륨 3.13 / 3.6 TB 사용',target:'data-page="storage"',link:'디스크 보기'}];
    const container = server.records.find((item) => item.restarts && item.run);
    if (container) issues.push({tone:'warn',graphic:'rotate-ccw',title:`재시작 반복 · ${container.name}`,note:`오늘 ${container.restarts}회 · 메모리 부족`,target:`data-record="${container.id}"`,link:'컨테이너 열기'});
    return issues;
  }

  function overviewIssues(server) {
    const own = issuesFor(server);
    if (server.kind !== 'pve') return own;
    return own.concat(issuesFor(ubuntu).map((item) => ({...item,note:`ubuntu-home · ${item.note}`,target:'data-server="ubuntu"',link:'서버 열기'})))
      .sort((a,b) => Number(b.tone === 'down') - Number(a.tone === 'down'));
  }

  function issueList(issues, heading = '확인 필요') {
    if (!issues.length) return '';
    return `<section class="attention"><div class="section-title"><h2>${heading}</h2><span class="count">${issues.length}</span></div>
      <ul>${issues.map((item) => `<li class="${item.tone}"><span class="issue-flag">${statusLabel(item.tone === 'down' ? (item.target === 'data-open="failure-log"' ? '실패' : '오류') : '경고',item.tone,item.graphic)}</span><div><strong>${escapeHTML(item.title)}</strong><small>${escapeHTML(item.note)}</small></div>
        <button type="button" class="issue-link" ${item.target}>${item.link}${icon('chevron-right')}</button></li>`).join('')}</ul></section>`;
  }

  function containerPowerButton(container,vm = null) {
    const label = container.run ? '중지' : '시작';
    const unavailable = containerPowerUnavailable(getServer(),vm);
    return `<button type="button" class="action container-power" data-container-power="${container.run ? 'stop' : 'start'}" data-container-id="${escapeHTML(container.id)}" ${vm ? `data-owner-vm="${escapeHTML(vm.id)}"` : ''} aria-label="${escapeHTML(container.name)} ${label}" ${unavailable ? `disabled title="${escapeHTML(unavailable)}"` : ''}>${icon(container.run ? 'square' : 'play')}${label}</button>`;
  }

  function recordsTable(server, records, overview = false, owner = null) {
    const pve = server.kind === 'pve';
    const title = pve ? 'VM 및 LXC' : 'Docker 컨테이너';
    const controls = overview ? pageAction(pve ? 'guests' : 'docker','전체 보기') : `<small class="muted">${records.length}개</small>`;
    const locationLabel = pve ? '노드' : '포트';
    const columns = [locationLabel,'CPU','메모리'].map((label) => `<span class="desktop-cell">${label}</span>`).join('');
    const entries = records.map((record) => {
      const [status,tone] = guestHealth(server,record);
      const dockerInfo = record.dockerHost ? (dockerUnavailable(server,record) ? ' · Docker' : ` · Docker ${record.dockerHost.records.length}`) : '';
      const identity = pve ? `${record.id} · ${record.kind}${dockerInfo}` : record.host;
      const mobileHost = pve && overview ? `<span class="mobile-host"> · ${escapeHTML(record.host)}</span>` : '';
      const memory = pve && record.used != null ? `${record.used} / ${record.memory} GiB` : `${record.memory} GB`;
      const memoryReading = recordStatus(server,record)[1] === 'down' || (!pve && !record.run) ? '—' : memory;
      const details = `<span class="desktop-cell mono"><small class="cell-label">${locationLabel}</small>${escapeHTML(pve ? record.host : record.port)}</span><span class="desktop-cell numeric"><small class="cell-label">CPU</small>${recordStatus(server,record)[1] === 'up' ? `${record.cpu}%` : '—'}</span><span class="desktop-cell numeric"><small class="cell-label">메모리</small>${memoryReading}</span>`;
      const target = owner ? containerTarget(owner,record) : `data-record="${escapeHTML(record.id)}"`;
      const detailsButton = `<button type="button" class="record-grid table-row ${tone}" ${target}><span class="record-name">${icon(kindIcon(record))}<span><strong>${escapeHTML(record.name)}</strong><small>${escapeHTML(identity)}${mobileHost}</small></span></span>${statusLabel(status,tone)}${details}</button>`;
      return pve ? detailsButton : `<div class="container-line">${detailsButton}${containerPowerButton(record,owner)}</div>`;
    }).join('');
    const headings = `<div class="record-grid table-title" aria-hidden="true"><span>이름</span><span>상태</span>${columns}</div>`;
    const tableHead = pve ? headings : `<div class="container-line container-table-head">${headings}<span aria-hidden="true">작업</span></div>`;
    return `<section class="panel table-panel"><div class="panel-head"><h2>${title}</h2>${controls}</div><div class="table-scroll" tabindex="0" role="region" aria-label="${title} 표">${tableHead}${entries || '<p class="empty">표시할 항목이 없습니다.</p>'}</div></section>`;
  }

  function overview(server) {
    const pve = server.kind === 'pve';
    const {cpu,cores,memory,incoming} = resourceUsage(server);
    const activeNodes = server.nodes.length - server.stoppedNodes.length;
    const history = chartSamples(server);
    const cards = [
      ...(pve ? [overviewMetric('노드',`${activeNodes} / ${server.nodes.length}`,'온라인')] : []),
      overviewMetric('CPU',`${cpu} %`,`${cores} vCPU`,history.map((sample) => sample.cpu)),
      overviewMetric('메모리',memory.used,`전체 ${memory.total} · ${memory.percent}%`,history.map((sample) => sample.memory)),
      overviewMetric('네트워크',incoming,'수신 속도',[17,19,42,22,25,50,61,27,34,43,28,32,24,40]),
      overviewMetric('디스크 I/O',pve ? '36 MB/s' : '12 MB/s','읽기 속도',[20,28,21,43,25,30,23,57,65,27,37,25,29,34]),
      pve ? overviewMetric('백업 저장소',`${(100-server.backupFree/2048*100).toFixed(1)} %`,`${server.backupFree.toFixed(1)} GiB 남음`,null,server.backupFree < 18 ? 'down' : '')
        : overviewMetric('데이터 디스크','87 %','/mnt/data',null,'warn'),
      ...(!pve && server.docker ? [overviewMetric('컨테이너',`${server.records.filter((item) => item.run).length} / ${server.records.length}`,'실행 중')] : [])
    ];
    const actions = pve ? hostPowerButton(server) + shutdownButton(server) + action('create','VM·LXC 만들기','plus','primary',true)
      : action('shell-drawer','SSH 터미널','terminal','',true) + (server.docker ? action('prune-dialog','Docker 정리',null,'',true) : '')
        + (server.guest ? action('power','VM 전원','power','',true) : shutdownButton(server));
    const meta = pve ? `${escapeHTML(server.name)} · Proxmox VE · 노드 ${server.nodes.length}대` : `${escapeHTML(server.address)} · ${hostTypes[server.kind]} · ${routeInfo().text}`;
    const head = `<header class="page-head overview-head"><div><small class="page-context">${pve ? '인프라 / 가상화' : server.guest ? '인프라 / 가상 서버' : '인프라 / 독립 서버'}</small><h1>${pve ? '데이터센터' : escapeHTML(server.name)}</h1><p>${meta}</p></div><div class="title-actions">${actions}</div></header>`;
    const recent = appearance.recent ? panel('최근 작업',taskRows(server.tasks.slice(0,3)),pageAction('tasks','전체 작업 기록')) : '';
    if (allNodesOff(server)) return head + panel('모든 물리 노드가 꺼져 있습니다',row(server.name,'물리 서버 전원에서 다시 켤 노드를 선택하세요.','','power-off')) + nodesView(server) + recent;
    if (!pve && !server.guest && server.down) return head + panel('컴퓨터가 꺼져 있습니다',row(server.name,server.docker ? '서비스와 Docker 컨테이너가 중단되었습니다.' : '컴퓨터를 켜면 다시 접속할 수 있습니다.',action('wake-computer','컴퓨터 켜기','power')));
    if (!available()) return head + panel('연결할 수 없음',row(server.name,'마지막으로 수신한 연결 상태가 오프라인입니다.',action('reconnect','다시 연결','refresh-cw')));
    if (server.kind === 'ssh') return head + panel('접속 정보',row('SSH 호스트',server.address,pageAction('connection','연결 보기'),'terminal'))
      + (server.docker ? recordsTable(server,server.records,true) : '') + recent;
    const rank = {down:0,warn:1,up:2};
    const guests = [...server.records].sort((a,b) => (rank[guestHealth(server,a)[1]] ?? 3) - (rank[guestHealth(server,b)[1]] ?? 3));
    const readings = pve && server.stoppedNodes.length ? nodesView(server) : `<dl class="overview-metrics" aria-label="현재 리소스 사용량">${cards.join('')}</dl>`;
    const issues = appearance.issues ? issueList(overviewIssues(server),pve ? '확인 필요' : '최근 알림') : '';
    const inventory = pve || server.docker ? `<div data-overview-section="docker">${recordsTable(server,guests,true)}</div>` : '';
    const services = !pve ? `<div data-overview-section="services">${panel('서비스',serviceRows(server),pageAction('services','전체 보기'))}</div>` : '';
    const storage = !pve ? `<div data-overview-section="storage">${storageView(server)}</div>` : '';
    return head + (appearance.resources ? readings : '') + `<div class="overview-sections">
      ${issues}${inventory}${services}${storage}${recent ? `<div class="overview-recent">${recent}</div>` : ''}
    </div>`;
  }

  function resourceTrends(cpu,used,total) {
    const metrics = [['CPU',cpu],['메모리',total && used != null ? Math.round(used/total*100) : null]];
    return `<section class="trend-pair" aria-label="최근 24시간 사용 추이">${metrics.map(([label,current]) => {
      if (current == null) return panel(label,'<p class="muted">측정 기록이 없습니다.</p>');
      const recent = historicalSamples['24h'];
      const values = recent.map((sample) => Math.max(0,Math.min(100,current+(sample-recent.at(-1))*(label === 'CPU' ? .65 : .18))));
      const points = values.map((n,i) => `${i*300/(values.length-1)},${100-n}`).join(' ');
      return `<div class="trend"><div class="section-title"><h2>${label}</h2><strong>${current}%</strong></div><div class="trend-plot"><span aria-hidden="true"><b>100%</b><b>50%</b><b>0%</b></span><svg viewBox="0 0 300 100" preserveAspectRatio="none" role="img" aria-label="${label} 최근 24시간 추이"><polyline points="${points}"/></svg></div><small>24시간 전 <span>지금</span></small></div>`;
    }).join('')}</section>`;
  }

  function nodeDetail(server) {
    const index = server.nodes.findIndex((node) => node.name === state.nodeName);
    if (index < 0) return proxmoxWorkspace.renderPage('pve-nodes');
    const node = server.nodes[index];
    const records = server.records.filter((record) => record.host === node.name);
    const online = !server.stoppedNodes.includes(node.name);
    const shell = `<button type="button" class="action" data-open="pve-shell" data-entry="${index}" ${online ? disabled() : 'disabled'}>${icon('terminal')}${escapeHTML(node.name)} 셸</button>`;
    const [used,total] = node.memory.split(' / ').map(parseFloat);
    const sampled = defaultNodes.some((sample) => sample.name === node.name);
    const network = index === 0 ? '62 Mb/s' : '22 Mb/s';
    const io = index === 0 ? '28 MB/s' : '8 MB/s';
    const rootDisk = index === 0 ? '38 %' : '44 %';
    const metrics = [
      overviewMetric('CPU',online ? `${node.cpu} %` : '—','12 스레드'),
      overviewMetric('메모리',online ? `${used} GiB` : '—',`전체 ${total} GiB`),
      overviewMetric('네트워크',online && sampled ? network : '—','수신 속도'),
      overviewMetric('디스크 I/O',online && sampled ? io : '—','읽기 속도'),
      overviewMetric('루트 디스크',online && sampled ? rootDisk : '—','local-lvm'),
      overviewMetric('게스트',String(records.length),`${records.filter((record) => recordStatus(server,record)[1] === 'up').length}개 실행 중`)
    ];
    const power = hostPowerButton(server,index) + shutdownButton(server,index);
    const uptime = online ? node.uptime || '미확인' : '종료됨';
    return `${header(node.name,`${node.address} · ${node.route || routeInfo().text} · Proxmox VE 8.3.2 · ${online ? '가동 '+uptime : uptime}`,shell + power,{page:'pve-nodes',label:'노드 목록'})}
      <div class="node-state">${chip(online ? '온라인' : '종료됨',online ? 'up' : 'down')}</div>
      ${issueList(issuesFor(server).filter((item) => item.node === node.name))}<dl class="overview-metrics" aria-label="노드 리소스 사용량">${metrics.join('')}</dl>
      ${online ? resourceTrends(node.cpu,used,total) : ''}
      ${recordsTable(server,records)}
      ${panel('이 노드의 작업',taskRows(server.tasks.filter((item) => item.node === node.name)))}
      ${panel('노드 정보',row('주소',node.address)+row('연결 방식',node.route || routeInfo().text)+row('가동 시간',uptime)+row('클러스터',server.name))}`;
  }

  function vmOwnerOf(host) {
    if (host.guest) {
      for (const cluster of servers) {
        const vm = cluster.kind === 'pve' && cluster.records.find((item) => item.dockerHost === host);
        if (vm) return {cluster,vm};
      }
    }
    return null;
  }

  function vmOwnerLink(host) {
    const owner = vmOwnerOf(host);
    if (!owner) return '';
    const {cluster,vm} = owner;
    return `<button type="button" class="text-button" data-server="${escapeHTML(cluster.id)}" data-record="${escapeHTML(vm.id)}" data-target-detail="docker">${icon('monitor')}VM ${escapeHTML(vm.id)} 열기</button>`;
  }

  function listPage(server) {
    const pve = server.kind === 'pve';
    const filters = pve ? [['all','전체'],['VM','VM'],['LXC','LXC']] : [['all','전체'],['running','실행 중'],['stopped','정지']];
    let records = server.records;
    if (state.filter !== 'all') records = records.filter((record) => pve ? record.kind === state.filter : record.run === (state.filter === 'running'));
    const running = server.records.filter((record) => recordStatus(server,record)[1] === 'up').length;
    return `${header(pve ? 'VM 및 LXC' : 'Docker', `${running}개 실행 중 · ${server.records.length}개 전체`, pve ? action('create','VM·LXC 만들기','plus','primary',true) : vmOwnerLink(server) + '<button type="button" class="action" data-page="cleanup">정리</button>')}<div><div class="segment" role="group" aria-label="목록 필터">${filters.map(([value,label]) => `<button type="button" data-filter="${value}" aria-pressed="${state.filter === value}">${label}</button>`).join('')}</div></div>${recordsTable(server, records)}`;
  }

  const terminalSessions = new Map();
  const terminalLineLimit = 5000;
  const terminalByteLimit = 512 * 1024;
  const encoder = new TextEncoder();

  function terminalEntry(lines) {
    const text = lines.join('\n');
    const count = text.split('\n').length;
    const bytes = encoder.encode(text).length + 1;
    if (count <= terminalLineLimit && bytes <= terminalByteLimit) return {lines,count,bytes};
    // 한 번에 한도를 넘는 출력도 최신 줄은 남깁니다. 잘린 UTF-8 문자는 보관하지 않습니다.
    const tail = encoder.encode(text).subarray(-terminalByteLimit + 128);
    const recent = new TextDecoder().decode(tail).replace(/^\uFFFD/,'').split('\n').slice(1-terminalLineLimit);
    return terminalEntry(['… 이전 출력 생략',recent.join('\n')]);
  }

  function appendTerminalEntry(session,entry,transcript,prompt) {
    // 명령과 응답을 함께 제거해 기록과 화면의 크기를 동일하게 제한합니다.
    while (session.entries.length && (session.count + entry.count > terminalLineLimit || session.bytes + entry.bytes > terminalByteLimit)) {
      const oldest = session.entries.shift();
      session.count -= oldest.count;
      session.bytes -= oldest.bytes;
      transcript.firstElementChild.remove();
      if (transcript.firstChild?.nodeType === Node.TEXT_NODE) transcript.firstChild.remove();
    }
    transcript.insertAdjacentHTML('beforeend',(session.entries.length ? '\n' : '')+terminalOutput(entry.lines,prompt));
    session.entries.push(entry);
    session.count += entry.count;
    session.bytes += entry.bytes;
  }

  function rememberTerminal(screen) {
    if (!screen?.clientHeight) return;
    const session = terminalSessions.get(screen.closest('.terminal').dataset.session);
    session.top = screen.scrollHeight - screen.clientHeight - screen.scrollTop <= 1 ? null : screen.scrollTop;
  }

  function restoreTerminal(parent) {
    const screen = parent.querySelector('.terminal-screen');
    if (!screen) return;
    const session = terminalSessions.get(screen.closest('.terminal').dataset.session);
    screen.scrollTop = session.top ?? screen.scrollHeight;
  }

  root.addEventListener('scroll',(event) => {
    if (event.target.matches('.terminal-screen')) rememberTerminal(event.target);
  },true);

  function terminalOutput(lines,prompt) {
    const output = lines.map((line) => line.startsWith('$ ')
      ? `<span class="terminal-command"><span class="terminal-prompt">${escapeHTML(prompt)}</span> ${escapeHTML(line.slice(2))}</span>`
      : escapeHTML(line)).join('\n');
    return `<span>${output}</span>`;
  }

  function terminalView(key, label, title) {
    if (!terminalSessions.has(key)) {
      const initial = terminalEntry(['사용 가능한 명령을 보려면 help를 입력하세요.']);
      terminalSessions.set(key,{entries:[initial],count:initial.count,bytes:initial.bytes,top:null});
    }
    const prompt = `${label} ~ %`;
    return `<section class="terminal" data-session="${escapeHTML(key)}" aria-label="${escapeHTML(title)}">
      <header class="terminal-head">
        <span class="terminal-lights" aria-hidden="true"><i></i><i></i><i></i></span>
        <h2 title="${escapeHTML(label)}">${icon('square-terminal')}<span>${escapeHTML(label)}</span></h2>
        <div class="terminal-tools"><span class="terminal-status">${available() ? '데모 셸' : '연결 끊김'}</span>
          <button type="button" class="terminal-expand" data-terminal-expand aria-label="터미널 전체 화면" aria-pressed="false" title="터미널 전체 화면">${icon('maximize-2')}</button></div>
      </header>
      <div class="terminal-screen" tabindex="0" role="region" aria-label="터미널 기록 및 입력">
        <pre role="log" aria-label="터미널 출력" aria-live="polite">${terminalSessions.get(key).entries.map(entry => terminalOutput(entry.lines,prompt)).join('\n')}</pre>
        <form id="hsm-terminal-form"><span class="terminal-prompt" aria-hidden="true">${escapeHTML(prompt)}</span>
          <input name="command" aria-label="데모 셸 명령" autocomplete="off" autocapitalize="none" spellcheck="false" enterkeyhint="go" ${disabled()}>
        </form>
      </div></section>`;
  }

  function setTerminalExpanded(terminal,expanded) {
    const toggle = terminal.querySelector('[data-terminal-expand]');
    const label = expanded ? '전체 화면 종료' : '터미널 전체 화면';
    toggle.setAttribute('aria-pressed',String(expanded));
    toggle.setAttribute('aria-label',label);
    toggle.title = label;
    toggle.innerHTML = icon(expanded ? 'minimize-2' : 'maximize-2');
    refreshIcons();
  }

  async function toggleTerminalScreen(terminal) {
    if (document.fullscreenElement === terminal) { await document.exitFullscreen(); return; }
    const overlay = terminal.closest('.terminal-overlay');
    if (overlay) { overlay.close(); return; }
    if (document.fullscreenEnabled && terminal.requestFullscreen) {
      try { await terminal.requestFullscreen(); return; }
      catch { /* Embedded consoles can use the modal even when fullscreen is unavailable. */ }
    }
    const marker = document.createComment('terminal');
    const modal = document.createElement('dialog');
    modal.className = 'terminal-overlay';
    modal.setAttribute('aria-label',terminal.getAttribute('aria-label'));
    terminal.before(marker);
    const screen = terminal.querySelector('.terminal-screen');
    const scrollTop = screen.scrollTop;
    root.append(modal);
    modal.append(terminal);
    modal.addEventListener('close',() => {
      const top = screen.scrollTop;
      marker.replaceWith(terminal);
      modal.remove();
      setTerminalExpanded(terminal,false);
      screen.scrollTop = top;
      terminal.querySelector('[data-terminal-expand]').focus({preventScroll:true});
    },{once:true});
    modal.showModal();
    setTerminalExpanded(terminal,true);
    screen.scrollTop = scrollTop;
    terminal.querySelector('[data-terminal-expand]').focus({preventScroll:true});
  }

  document.addEventListener('fullscreenchange',() => {
    const terminal = document.fullscreenElement?.closest('.terminal') || root.querySelector('.terminal:has([data-terminal-expand][aria-pressed="true"])');
    if (terminal) setTerminalExpanded(terminal,document.fullscreenElement === terminal || Boolean(terminal.closest('.terminal-overlay')));
  });

  function containerTarget(vm,container) {
    return `data-vm-container="${escapeHTML(container.id)}" data-owner-vm="${escapeHTML(vm.id)}" aria-haspopup="dialog"`;
  }

  function dockerUnavailable(cluster,vm) {
    if (cluster.down || cluster.route === 'offline' || cluster.stoppedNodes.includes(vm.host)) return '소속 노드에 연결할 수 없습니다.';
    if (!vm.run || vm.paused || vm.template) return 'VM이 실행 중일 때 컨테이너 상태를 확인할 수 있습니다.';
    if (vm.dockerHost.down || vm.dockerHost.route === 'offline') return 'VM의 Docker 호스트에 연결할 수 없습니다.';
    return '';
  }

  function containerPowerUnavailable(server,vm) {
    if (vm) return dockerUnavailable(server,vm);
    const owner = vmOwnerOf(server);
    if (owner) return dockerUnavailable(owner.cluster,owner.vm);
    return server.down || server.route === 'offline' ? 'Docker 호스트에 연결할 수 없습니다.' : '';
  }

  function vmDockerTab(cluster,vm) {
    const host = vm.dockerHost;
    const unavailable = dockerUnavailable(cluster,vm);
    if (unavailable) return panel('Docker 컨테이너',row('상태 확인 불가',unavailable,'','unplug'));
    const running = host.records.filter((container) => container.run).length;
    const management = servers.includes(host) ? `<button type="button" class="text-button" data-server="${escapeHTML(host.id)}" data-target-page="docker">호스트에서 관리</button>` : '';
    return `<div class="vm-docker-summary"><div class="vm-docker-counts">${statusLabel(`실행 중 ${running}`,'up')}${statusLabel(`정지 ${host.records.length-running}`,'off')}</div>${management}</div>`
      + recordsTable(host,host.records,false,vm);
  }

  function inspectVmContainer(vmId,containerId) {
    const cluster = getServer();
    const vm = cluster.records.find((item) => item.id === vmId);
    const container = vm?.dockerHost?.records.find((item) => item.id === containerId);
    if (!container) return;
    if (state.page !== 'detail' || state.recordId !== vm.id || state.detail !== 'docker') window.scrollTo(0,0);
    Object.assign(state,{page:'detail',recordId:vm.id,detail:'docker',sidebarView:'resources'});
    collapsedNodes.delete(nodeKey(cluster,vm.host));
    render();
    if (dockerUnavailable(cluster,vm)) return;
    const rowButton = workspace.querySelector(`[data-vm-container="${CSS.escape(container.id)}"]`);
    rowButton?.focus({preventScroll:true});
    const [status,tone] = guestHealth(vm.dockerHost,container);
    const fields = [['이미지',container.host],['게시 포트',container.port === '—' ? '없음' : container.port],['CPU',container.run ? `${container.cpu}%` : '—'],['메모리',container.run ? `${container.memory} GB` : '—']];
    showDrawer('Docker 컨테이너',`<div class="container-location">${icon('server')}${escapeHTML(vm.host)}<span>/</span>VM ${escapeHTML(vm.id)} · ${escapeHTML(vm.name)}</div>
      <div class="container-heading"><h3>${escapeHTML(container.name)}</h3>${statusLabel(status,tone)}</div>
      <dl class="container-properties">${fields.map(([key,value]) => `<div><dt>${key}</dt><dd>${escapeHTML(value)}</dd></div>`).join('')}</dl><div class="container-drawer-actions">${containerPowerButton(container,vm)}</div>`);
  }

  function recordDetail(server, record) {
    const pve = server.kind === 'pve';
    const tabs = pve ? [['summary','요약'],['hardware','하드웨어'],['console','콘솔'],['snapshots','스냅샷'],['backups','백업']] : [['summary','요약'],['console','콘솔']];
    if (record.dockerHost) tabs.splice(1,0,['docker','Docker']);
    const nodeOffline = pve && server.stoppedNodes.includes(record.host);
    const powerLabel = (label) => record.dockerHost && state.detail === 'docker' ? `VM ${label}` : label;
    const offlineReason = record.kind === 'Docker' ? containerPowerUnavailable(server,null) : '';
    const powerCommand = offlineReason ? chip(offlineReason,'down')
      : nodeOffline ? chip('호스트 노드 종료됨','down')
      : record.template ? chip('템플릿')
      : record.paused ? action('record-resume',powerLabel('재개'),'play','primary',true)
      : record.run ? action('record-stop',powerLabel(pve ? '종료' : '중지'),'square','',true) + action('record-restart',powerLabel('재시작'),'rotate-cw','',true)
      : action('record-start',powerLabel('시작'),'play','primary',true);
    let body = '';
    if (state.detail === 'summary') {
      const [status] = recordStatus(server,record);
      let commands = '<button type="button" class="action" data-page="cleanup">Docker 정리</button>';
      if (pve) {
        commands = action('migrate','마이그레이션','arrow-right-left','',true) + action('clone','복제','copy','',true);
        if (!nodeOffline && record.run && !record.paused && record.kind === 'VM') commands += action('record-pause','일시 중지','pause','',true);
        if (!nodeOffline && record.run) commands += action('record-force-stop','강제 종료','circle-stop','',true);
        if (!record.run && !record.template) commands += action('record-template','템플릿 변환','package','',true);
        commands += action('remove-guest','삭제','trash-2','danger',true);
      }
      body = `<div class="stats resource-strip">${stat('상태',status,pve ? `ID ${record.id}` : 'Docker','activity')}${stat('CPU',`${record.run && !record.paused && !nodeOffline ? record.cpu : 0}%`,pve ? `${record.cores} vCPU` : '최근 측정','cpu')}${stat('메모리',`${record.memory} GB`,pve ? '할당 메모리' : '최근 사용량','memory-stick')}${stat(pve ? '가상 디스크' : '게시 포트',pve ? `${record.disk} GB` : record.port,pve ? escapeHTML(record.host) : 'TCP','hard-drive')}</div>${panel('관리',`<div class="actions">${commands}</div>`)}`;
    } else if (state.detail === 'docker' && record.dockerHost) {
      body = vmDockerTab(server,record);
    } else if (state.detail === 'hardware') {
      body = panel('하드웨어',row('CPU',`${record.cores} vCPU`)
        + row('메모리',`${record.memory} GB`) + row('디스크',`${record.disk} GB · local-lvm`)
        + row('네트워크',record.bridge || 'vmbr0') + row(record.kind === 'LXC' ? '템플릿' : '시작 미디어',record.media || '등록된 미디어 없음')
        + (record.kind === 'VM' ? row('Cloud-Init 사용자',record.cloudInit || '미설정') : ''),action('hardware','구성 편집','pencil','',true));
    } else if (state.detail === 'console') {
      body = record.run && !record.paused && !nodeOffline && !offlineReason ? terminalView(`${server.id}/${record.id}`, record.name, pve ? '게스트 콘솔' : '컨테이너 콘솔') : '<section class="panel"><p class="muted">호스트와 게스트가 실행 중이면 콘솔을 열 수 있습니다.</p></section>';
    } else {
      const snapshot = state.detail === 'snapshots';
      const label = snapshot ? '스냅샷' : '백업';
      const entries = snapshot ? record.snapshots : record.backups;
      body = `<section class="panel"><div class="panel-head"><h2>${label}</h2>${action(snapshot ? 'snapshot' : 'backup',`${label} 만들기`,'plus','primary',true)}</div><div class="rows">${entries.length ? entries.map((entry, index) => `<div class="generic-row"><span class="server-icon">${icon(snapshot ? 'camera' : 'archive')}</span><div><strong>${escapeHTML(entry.name)}</strong><small class="muted">${entry.date}</small></div><button type="button" class="action" data-open="${snapshot ? 'restore-snapshot' : 'restore-backup'}" data-entry="${index}" ${disabled()}>복원</button></div>`).join('') : '<p class="muted">저장된 항목이 없습니다.</p>'}</div></section>`;
    }
    if (pve && state.detail === 'summary') {
      body = issueList(issuesFor(server).filter((item) => item.record === record.id)) + body + (record.run && !record.paused && !nodeOffline ? resourceTrends(record.cpu,record.used,record.memory) : '') + panel('게스트 정보',row('소속 노드',record.host,`<button class="text-button" type="button" data-node="${escapeHTML(record.host)}">노드 열기</button>`)+row('주소',record.ip || '미등록')+row('운영체제',record.os || '미확인'));
    }
    if (record.backupIssue && state.detail === 'backups') {
      body = `<section class="backup-error">${statusLabel('실패','down')}<h2>저장 공간 부족으로 백업이 중단됐습니다</h2><p>오늘 03:00 · nas-backup · No space left on device</p><div class="actions">${action('failure-log','작업 로그','file-text')}${pageAction('pve-storage','저장소 보기')}${action('retry-job','다시 시도','rotate-cw','',true)}</div></section>` + body;
    }
    const back = pve ? {page:'guests',label:'VM·LXC 목록'} : {page:'docker',label:'Docker 목록'};
    return `${header(record.name,pve ? `${record.kind} ${record.id} · ${record.host}` : record.host,powerCommand,back)}<nav class="detail-tabs" aria-label="항목 관리">${tabs.map(([value,label]) => `<button type="button" data-detail="${value}" ${state.detail === value ? 'aria-current="page"' : ''}>${value === 'docker' ? icon('boxes') : ''}${label}${value === 'backups' && record.backupIssue ? '<small class="fail-count">실패 1</small>' : ''}</button>`).join('')}</nav>${body}`;
  }

  function connection(server) {
    const route = routeInfo();
    const resolved = getServer().route === 'relay';
    const options = [['lan','집 안 · 직접'],['relay','집 밖 · 중계'],['offline','연결 끊김']];
    const select = `<label class="route-select">연결 방식<select id="hsm-scenario">${options.map(([key,label]) => `<option value="${key}" ${key === getServer().route ? 'selected' : ''}>${label}</option>`).join('')}</select></label>`;
    const path = `<div class="route-map"><span class="route-node">${icon('monitor')}브라우저</span>${icon('arrow-right')}${resolved ? `<span class="route-node">${icon('globe')}중계</span>${icon('arrow-right')}` : ''}<span class="route-node">${icon('server')}${escapeHTML(server.name)}</span></div>`;
    return header('연결',serverKind(server),action('verify','연결 확인','refresh-cw'))
      + panel('현재 경로',path,chip(route.text,route.tone,route.icon))
      + panel('접속 정보',row('직접 연결 주소',server.address,chip('LAN')) + row('응답 시간','현재 연결 경로',value(route.delay)))
      + panel('데모 연결 시나리오',select);
  }

  function panel(title, contents, controls = '') {
    return `<section class="panel"><div class="panel-head"><h2>${title}</h2>${controls}</div>${contents}</section>`;
  }

  function row(title, detail, right = '', graphic = '') {
    return `<div class="generic-row">${graphic ? `<span class="server-icon">${icon(graphic)}</span>` : ''}<div><strong>${escapeHTML(title)}</strong>${detail ? `<small class="muted">${escapeHTML(detail)}</small>` : ''}</div>${right}</div>`;
  }

  function value(text) {
    return `<span class="mono muted">${escapeHTML(text)}</span>`;
  }

  function entryAction(command, index, label, lock = true) {
    return `<button type="button" class="action" data-open="${command}" data-entry="${index}" ${lock ? disabled() : ''}>${label}</button>`;
  }

  function serviceRows(server, compact = false) {
    const services = compact ? [...server.services].sort((a,b) => (b.status === 'warn') - (a.status === 'warn')).slice(0, 2) : server.services;
    return services.map((service) => {
      const status = statusLabel(service.status === 'up' ? '실행 중' : service.status === 'off' ? '대기' : '주의',service.status);
      return row(service.name,service.detail, compact ? status : `<span class="actions">${status}${entryAction('restart-service',server.services.indexOf(service),'재시작')}</span>`);
    }).join('');
  }

  function taskRows(tasks) {
    return tasks.map((task) => row(task.label,task.detail,task.failed ? `<span class="actions">${value(task.time)}${action('failure-log','작업 로그',null)}</span>` : value(task.time))).join('') || '<p class="muted">기록된 작업이 없습니다.</p>';
  }

  function storageView(server) {
    const storage = server.kind === 'pve'
      ? [['local-lvm','VM 디스크','380 / 640 GB',59],['local','ISO · 컨테이너 템플릿','62 / 160 GB',39],['nas-backup','NFS',`${server.backupFree.toFixed(1)} GiB 남음`,100-server.backupFree/2048*100]]
      : [['시스템 볼륨','/ · nvme0n1p2','98 / 238 GB',41],['데이터 볼륨','/mnt/data · sda1','3.13 / 3.6 TB',87],['백업 볼륨','/mnt/backup · sdb1','1.07 / 2.0 TB',54]];
    const items = storage.map(([name, type, used, ratio]) => `<div class="generic-row"><span class="server-icon">${icon('hard-drive')}</span><div><strong>${name}</strong><small class="muted">${type}</small><div class="meter" aria-hidden="true"><span style="width:${ratio}%"></span></div></div><span class="actions">${ratio >= 85 ? statusLabel(`${Math.round(ratio)}%`,'warn') : ''}${value(used)}</span></div>`).join('');
    return panel(server.kind === 'pve' ? '클러스터 저장소' : '마운트 및 용량',items);
  }

  function hostedServiceView(server, page) {
    const cloud = page === 'dns' ? panel('Cloudflare',row('DNS 연결','예시 계정과 도메인으로 DNS 관리 화면을 체험합니다.',pageAction('cloudflare','Cloudflare DNS 열기'),'cloud')) : '';
    if (server.kind === 'pve') {
      const links = servers.filter((item) => item.kind !== 'pve' && item.kind !== 'ssh').map((item) =>
        `<button type="button" class="action" data-server="${item.id}" data-target-page="${page}">${icon('server')}${escapeHTML(item.name)}</button>`).join('');
      return cloud + panel('서비스 호스트 선택', `<div class="summary-result"><p class="muted">이 서비스를 실행하는 Linux 컴퓨터를 선택하세요.</p><div class="actions">${links}</div></div>`);
    }
    if (page === 'dns') {
      const records = server.dns.map((record,index) => row(record.name, `${record.type} · ${record.value} · TTL ${record.ttl}초`, entryAction('edit-dns',index,'편집'))).join('');
      return cloud + panel('DNS 레코드',records,action('add-dns','레코드 추가','plus','primary',true));
    }
    if (page === 'mail') {
      const count = server.mailQueue;
      return panel('메일 전송',row('SMTP','mail.example.net · TLS',chip(count ? '대기 중' : '정상',count ? 'warn' : 'up'),'mail')
        + row('전송 대기',count ? `${count}건 · 최근 확인 10:32` : '대기 중인 메일 없음',count ? action('mail-retry','다시 시도','rotate-cw','',true) : value('0건')));
    }
    const databases = server.databases.map((item,index) => row(item.name,`${item.engine} · ${item.detail}`,entryAction('backup-db',index,'백업'),'database')).join('');
    return panel('데이터베이스 목록',databases,action('add-db','데이터베이스 추가','plus','primary',true));
  }

  function alertsView(server) {
    const newCount = server.alerts.filter((item) => !item.read).length;
    const rows = server.alerts.map((item,index) => row(item.title,item.detail,item.read ? chip('확인함') : entryAction('read-alert',index,'확인 처리',false),item.tone === 'warn' ? 'triangle-alert' : 'bell')).join('');
    return panel('최근 알림',rows || '<p class="muted">새 알림이 없습니다.</p>',chip(`미확인 ${newCount}건`,newCount ? 'warn' : 'up'));
  }

  function thresholdStatus(label,usage,limit) {
    const exceeded = usage > limit;
    return `<div class="threshold-row">
      <div class="threshold-label"><strong>${label}</strong>${chip(exceeded ? '기준 초과' : '기준 이내',exceeded ? 'warn' : 'up')}</div>
      <div class="threshold-scale ${exceeded ? 'threshold-exceeded' : ''}" aria-hidden="true">
        <span class="threshold-fill" style="width:${usage}%"></span>
        <span class="threshold-limit" style="left:${limit}%"></span>
      </div>
      <div class="threshold-detail"><span>현재 <strong class="numeric">${usage}%</strong></span><span>기준 <strong class="numeric">${limit}%</strong></span></div>
    </div>`;
  }

  function monitoringView(server) {
    const {cpu,cores,memory,storage} = resourceUsage(server);
    const alerts = server.alerts.filter((item) => !item.read);
    const stats = [
      stat('CPU',`${cpu}%`,`${cores} vCPU`,'cpu'),
      stat('메모리',`${memory.percent}%`,`${memory.used} / ${memory.total}`,'memory-stick'),
      stat('스토리지',`${storage.percent}%`,`${storage.used} / ${storage.total}`,'hard-drive'),
      stat('미확인 알림',`${alerts.length}건`,pageAction('alerts','알림 보기'),'bell')
    ];
    const thresholds = thresholdStatus('CPU 사용률',cpu,server.thresholds.cpu)
      + thresholdStatus('스토리지 사용률',storage.percent,server.thresholds.disk);
    const inbox = alerts.slice(0,3).map((item) => row(item.title,item.detail,
      chip(({down:'실패',warn:'주의',up:'정상'})[item.tone] || '정보',item.tone),'bell')).join('')
      || '<p class="muted">확인할 알림이 없습니다.</p>';
    return `${!available() ? `<div class="alert-strip">${icon('triangle-alert')}연결이 끊겼습니다. 마지막으로 확인한 수치입니다.</div>` : ''}
      <section class="stats resource-strip monitoring-metrics" aria-label="현재 사용량">${stats.join('')}</section>
      <div class="monitoring-layout">
        ${chart(server)}
        ${panel('알림 기준',`<div class="threshold-list">${thresholds}</div>`,action('thresholds','기준 편집','sliders-horizontal','',true))}
      </div>
      <section class="overview-links overview-group" aria-label="알림 및 작업 기록">
        ${panel('미확인 알림',inbox)}
        ${panel('최근 작업',taskRows(server.tasks.slice(0,3)),pageAction('tasks','전체 보기'))}
      </section>`;
  }

  function automationView(server) {
    const rows = server.rules.map((rule,index) => row(rule.name,rule.trigger,entryAction('toggle-rule',index,rule.active ? '사용 중 · 끄기' : '꺼짐 · 켜기'),'workflow')).join('');
    const summary = server.summary ? `<p aria-live="polite">${escapeHTML(server.summary)}</p>` : '<p class="muted">서비스 상태, 미확인 알림과 최근 작업을 요약합니다.</p>';
    return panel('운영 요약',summary,action('summarize','요약 보기','sparkles'))
      + panel('자동화 규칙',rows,action('add-rule','규칙 추가','plus','',true));
  }

  function securityView(server) {
    const route = routeInfo();
    const access = row('접속 경로',route.text,chip(available() ? '등록 기기' : '오프라인',route.tone),'shield-check')
      + row('권한 범위',server.kind === 'pve' ? '클러스터 조회 · VM 관리' : '모니터링 · 승인된 관리 작업',chip('운영자'),'key-round');
    return panel('접속과 권한',access) + panel('감사 기록',taskRows(server.tasks));
  }

  function systemView(server) {
    const pve = server.kind === 'pve';
    const controls = `<div class="actions">${pve ? hostPowerButton(server) : pageAction('ssh','SSH 열기') + action('power','전원','power','',true)}</div>`;
    const rows = row('운영체제',pve ? 'Proxmox VE · Debian 기반' : hostTypes[server.kind],value(pve ? `${server.nodes.length} 노드` : '6 vCPU'))
      + row('서버 주소',server.address,chip(routeInfo().text,routeInfo().tone))
      + row('가동 시간','최근 부팅 이후',value(pve ? '12일 6시간' : '7일 2시간'));
    return panel('서버 정보',rows,controls) + (pve ? nodesView(server) : '');
  }

  function settingsView(server) {
    const sections = [['issues','경고 및 알림 목록'],['resources','리소스 사용량'],['recent','최근 작업']];
    const appearanceForm = `<form id="hsm-appearance-form" class="appearance-form">
      <div class="appearance-selects">${selectField('화면 테마','theme',[['system','시스템 설정'],['light','라이트'],['dark','다크']],appearance.theme)}
      ${selectField('목록 간격','density',[['standard','기본'],['compact','좁게']],appearance.density)}</div>
      <fieldset><legend>개요에 표시할 항목</legend>${sections.map(([key,label]) => `<label class="check"><input type="checkbox" name="${key}" ${appearance[key] ? 'checked' : ''}>${label}</label>`).join('')}</fieldset>
      <div class="appearance-footer"><small>표시 설정은 이 브라우저에 저장됩니다.</small>${action('reset-appearance','기본값 복원','rotate-ccw')}</div></form>`;
    return panel('화면 및 개요',appearanceForm)
      + panel('팀 관리',row('계정과 서버 공유','웹 서버에서 구성원을 초대하고 서버별 권한을 설정합니다.', '<a class="text-button" href="team.html">공유 콘솔 열기</a>','users'))
      + panel('외부 서비스',row('Cloudflare','계정 연결과 DNS 관리 미리보기',pageAction('cloudflare','Cloudflare DNS 열기'),'cloud'))
      + panel('기기별 설정',row('갱신 간격',server.name,value(`${server.settings.interval}초`))
      + row('상태 알림','상단 알림 버튼',chip(server.settings.alerts ? '켜짐' : '꺼짐',server.settings.alerts ? 'up' : '')),action('preferences','설정 편집','settings'))
      + panel('서버 연결',row('직접 연결 주소',server.address,pageAction('connection','연결 보기')))
      + panel('데모 환경',row('등록 환경 선택','각 환경의 첫 화면을 엽니다.', '<div class="actions"><a class="text-button" href="?proxmox=0">독립 Ubuntu만</a><a class="text-button" href="?">전체 환경</a></div>'));
  }

  function moduleView(server) {
    const page = state.page;
    const renderPage = {
      storage: storageView, dns: hostedServiceView, mail: hostedServiceView, database: hostedServiceView,
      alerts: alertsView, monitoring: monitoringView, automation: automationView, security: securityView,
      tasks: (current) => panel('최근 작업',taskRows(current.tasks)),
      system: systemView
    }[page];
    if (!renderPage) return overview(server);
    const monitoring = page === 'monitoring';
    const controls = monitoring ? action('refresh','새로고침','refresh-cw','',true) : '';
    return `${header(navigationEntries[page][0],monitoring ? `${server.updated} 갱신` : '',controls)}<div class="workspace-group">${renderPage(server,page)}</div>`;
  }

  function cleanupCandidates(server) {
    return server.cleanup.filter((item) => !item.containerId || server.records.some((record) => record.id === item.containerId && !record.run));
  }

  function applyCleanup(server,items) {
    const selected = new Set(items.map((item) => item.id));
    const stopped = new Set(items.map((item) => item.containerId).filter(Boolean));
    server.records = server.records.filter((record) => record.run || !stopped.has(record.id));
    server.cleanup = server.cleanup.filter((item) => !selected.has(item.id));
  }

  function cleanupView(server) {
    const candidates = cleanupCandidates(server);
    return `${header('Docker 정리','정리할 항목을 직접 선택합니다.','',{page:'docker',label:'Docker 목록'})}<section class="panel"><div class="panel-head"><h2>정리 후보</h2></div>${candidates.length ? `<form id="hsm-cleanup-form"><div class="rows">${candidates.map((item) => `<label class="generic-row check"><input type="checkbox" name="cleanup" value="${item.id}" ${disabled()}><div><strong>${item.name}</strong><small class="muted">${item.type}</small></div></label>`).join('')}</div><div class="actions"><button type="button" data-submit class="action danger" ${disabled()}>선택 항목 삭제</button></div></form>` : '<p class="muted">정리 대상이 없습니다.</p>'}</section>`;
  }

  function serverGraphic(server) {
    return server.kind === 'pve' ? 'layers' : server.guest || ['ubuntu-desktop','ssh'].includes(server.kind) ? 'monitor' : 'server';
  }

  function serverPicker(server) {
    const content = `<span class="server-icon">${icon(serverGraphic(server))}</span><span class="picker-text"><strong>${escapeHTML(server.name)}</strong><small>${serverKind(server)}</small></span>`;
    if (servers.length === 1) return `<div class="single-server">${content}</div>`;
    return `<button type="button" class="server-picker" data-open="switch-server" aria-haspopup="dialog" aria-label="서버 전환, 현재 ${escapeHTML(server.name)}">${content}${icon('arrow-left-right')}</button>`;
  }

  function openServerPicker(fromMenu) {
    const current = getServer();
    const options = servers.map((server) => `<button type="button" class="server-choice" data-choose-server="${escapeHTML(server.id)}" ${server === current ? 'aria-current="true"' : ''}>
      <span class="server-icon">${icon(serverGraphic(server))}</span><span class="choice-text"><strong>${escapeHTML(server.name)}</strong><small>${serverKind(server)}</small><span class="mono">${escapeHTML(server.address)}</span></span>
      ${server === current ? icon('check') : ''}</button>`).join('');
    dialog.classList.remove('management-dialog','side-drawer');
    dialog.innerHTML = `<div class="server-switch"><header><h2 id="hsm-dialog-title">서버 전환</h2><button type="button" class="icon-button" ${fromMenu ? 'data-picker-back aria-label="서버 메뉴로 돌아가기"' : 'data-close aria-label="닫기"'}>${icon(fromMenu ? 'arrow-left' : 'x')}</button></header><div class="server-choices">${options}</div></div>`;
    refreshIcons();
    if (!dialog.open) dialog.showModal();
    dialog.querySelector('[aria-current="true"]').focus();
  }

  function returnToServerMenu() {
    openNavigationMenu(true);
    dialog.querySelector('.server-picker')?.focus();
  }

  function environmentTree(server) {
    if (server.kind === 'pve') return resourceTree(server);
    if (server.kind === 'ssh') return ['overview','ssh',...(server.docker ? ['docker'] : []),'connection'].map((page) => navButton(server,page)).join('');
    const items = [['services','서비스',server.services.length],...(server.docker ? [['docker','Docker 컨테이너',server.records.length]] : []),['storage','디스크',3]];
    return `<button type="button" class="tree-item tree-root" data-page="overview">${icon('server')}${escapeHTML(server.name)}</button><ul class="tree-guests">${items.map(([page,label,count]) => `<li><button type="button" class="tree-item" data-section="${page}">${icon(navigationEntries[page][1])}${label}<small>${count}</small></button></li>`).join('')}</ul>`;
  }

  function vmDockerTree(cluster,vm) {
    if (!vm.dockerHost) return '';
    const offline = dockerUnavailable(cluster,vm);
    const containers = vm.dockerHost.records;
    const expanded = !offline && expandedDocker.has(vm);
    const active = state.page === 'detail' && state.recordId === vm.id && state.detail === 'docker';
    const label = `VM ${vm.id} ${vm.name} Docker 컨테이너`;
    const title = offline || label;
    const children = expanded ? containers.map((container) => {
      const [status,tone] = guestHealth(vm.dockerHost,container);
      const description = escapeHTML(`${container.name} · ${status}`);
      return `<li><button type="button" class="tree-item tree-container" ${containerTarget(vm,container)} title="${description}" aria-label="${description}">
        ${icon('container')}<span class="tree-name">${escapeHTML(container.name)}</span><span class="container-state ${tone}">${icon(stateIcons[tone] || 'circle-pause')}</span></button></li>`;
    }).join('') : '';
    return `<div class="vm-docker-tree"><div class="docker-branch">
      <button type="button" class="tree-toggle" data-docker-toggle="${escapeHTML(vm.id)}" aria-expanded="${expanded}" aria-label="${escapeHTML(label)} ${expanded ? '접기' : '펼치기'}" ${offline ? 'disabled' : ''}>${icon(expanded ? 'chevron-down' : 'chevron-right')}</button>
      <button type="button" class="tree-item docker-link" data-record="${escapeHTML(vm.id)}" data-target-detail="docker" aria-label="${escapeHTML(label)} 목록" title="${escapeHTML(title)}" ${active ? 'aria-current="page"' : ''}>
        ${icon('boxes')}<span>Docker</span>${offline ? icon('unplug') : ''}</button></div>
      ${expanded ? `<ul class="container-list" aria-label="${escapeHTML(label)}">${children || '<li class="tree-empty">컨테이너 없음</li>'}</ul>` : ''}</div>`;
  }

  function resourceTree(server) {
    const selectedNode = state.page === 'pve-node' ? state.nodeName
      : state.page === 'pve-shell' ? server.nodes[state.nodeSelection]?.name : null;
    const nodes = server.nodes.map((node) => {
      const name = escapeHTML(node.name);
      const expanded = !collapsedNodes.has(nodeKey(server,node.name));
      const online = !server.stoppedNodes.includes(node.name);
      const guests = server.records.filter((record) => record.host === node.name).map((record) => {
        const [status,tone] = guestHealth(server,record);
        const current = state.page === 'detail' && state.recordId === record.id && state.detail !== 'docker';
        return `<li><button type="button" class="tree-item tree-guest ${tone}" aria-label="${escapeHTML(`${record.kind} ${record.id} ${record.name} · ${status}`)}" data-record="${escapeHTML(record.id)}" ${current ? 'aria-current="page"' : ''} title="${escapeHTML(`${record.kind} ${record.id} · ${record.name} · ${status}`)}">
          ${icon(kindIcon(record))}<span class="tree-id mono">${escapeHTML(record.id)}</span><span class="tree-name">${escapeHTML(record.name)}</span>
        </button>${vmDockerTree(server,record)}</li>`;
      }).join('');
      return `<li><div class="tree-branch">
        <button type="button" class="tree-toggle" data-tree-toggle="${name}" aria-expanded="${expanded}" aria-label="${name} 리소스 ${expanded ? '접기' : '펼치기'}">${icon(expanded ? 'chevron-down' : 'chevron-right')}</button>
        <button type="button" class="tree-item tree-node" data-node="${name}" ${selectedNode === node.name ? 'aria-current="page"' : ''} title="${name}">
          ${icon('server')}<span class="tree-name">${name}</span>${online ? '' : '<small>종료됨</small>'}
        </button>
      </div><ul class="tree-guests" ${expanded ? '' : 'hidden'}>${guests || '<li class="tree-empty">등록된 VM·LXC 없음</li>'}</ul></li>`;
    }).join('');
    return `<button type="button" class="tree-item tree-root" data-page="overview" ${state.page === 'overview' ? 'aria-current="page"' : ''}>${icon('layers')}<span>데이터센터</span><small class="tree-count">${overviewIssues(server).length || ''}</small></button>
      <ul class="tree-nodes">${nodes}</ul>`;
  }

  function renderToolbar(server) {
    const issues = overviewIssues(server);
    const attention = document.getElementById('attention-trigger');
    attention.textContent = issues.length ? `확인 필요 ${issues.length}` : '모두 정상';
    attention.classList.toggle('has-issues',issues.length > 0);
    attention.hidden = !server.settings.alerts;
    const dark = appearance.theme === 'dark' || (appearance.theme === 'system' && matchMedia('(prefers-color-scheme: dark)').matches);
    const theme = document.getElementById('theme-trigger');
    theme.innerHTML = icon(dark ? 'sun' : 'moon');
    theme.setAttribute('aria-label',dark ? '밝은 테마로 전환' : '어두운 테마로 전환');
  }

  function renderSidebar(server) {
    const rail = document.getElementById('hsm-rail');
    const pve = server.kind === 'pve';
    const view = state.sidebarView;
    const sameNavigation = rail.dataset.server === server.id && rail.dataset.view === view;
    const previousScroll = sameNavigation ? rail.querySelector('.rail-navigation')?.scrollTop || 0 : 0;
    const selection = `${state.page}/${state.recordId || state.nodeName || ''}`;
    const changedSelection = rail.dataset.selection !== selection;
    rail.dataset.server = server.id;
    rail.dataset.view = view;
    rail.dataset.selection = selection;
    const switcher = `<div class="segment rail-switcher" role="group" aria-label="사이드바 보기">
      <button type="button" data-sidebar-view="resources" aria-pressed="${view === 'resources'}">${pve ? 'VM' : '서버'}</button>
      <button type="button" data-sidebar-view="management" aria-pressed="${view === 'management'}">관리</button>
    </div>`;
    const navigationMarkup = view === 'resources'
      ? `<nav class="rail-navigation resource-tree" aria-label="서버 리소스">${environmentTree(server)}</nav>`
      : `<nav class="rail-navigation section-nav" aria-label="관리 섹션">${sectionNavigation(server)}</nav>`;
    rail.innerHTML = `<div class="rail-inner">
      <div class="rail-server">${serverPicker(server)}</div>
      ${switcher}${navigationMarkup}<div class="rail-tools"><button type="button" class="text-button" data-page="connection">${icon(routeInfo().icon)}${routeInfo().text}</button>${action('add','서버 추가','plus')}</div>
    </div>`;
    const navigation = rail.querySelector('.rail-navigation');
    navigation.scrollTop = previousScroll;
    const active = navigation.querySelector('[aria-current="page"]');
    if ((sameNavigation && !changedSelection) || !active || !navigation.clientHeight) return;
    const viewport = navigation.getBoundingClientRect();
    const item = active.getBoundingClientRect();
    if (item.bottom > viewport.bottom) navigation.scrollTop += item.bottom - viewport.bottom + 4;
    if (item.top < viewport.top) navigation.scrollTop -= viewport.top - item.top + 4;
  }

  const monitoringClock = new Intl.DateTimeFormat('ko-KR',{timeZone:'Asia/Seoul',hourCycle:'h23',hour:'2-digit',minute:'2-digit',second:'2-digit'});
  let monitoringTimer;
  let syncMonitoringChart;
  function refreshMonitoring(server) {
    if (!available()) return;
    server.updated = monitoringClock.format(new Date());
    workspace.querySelector('.page-head p').textContent = `${server.updated} 갱신`;
    syncMonitoringChart?.();
  }

  function render() {
    rememberTerminal(workspace.querySelector('.terminal-screen'));
    const server = getServer();
    clearInterval(monitoringTimer);
    syncMonitoringChart = null;
    root.dataset.theme = appearance.theme;
    root.dataset.density = appearance.density;
    renderSidebar(server);
    renderToolbar(server);
    document.getElementById('hsm-phone-nav').innerHTML = compactNavigation(server);
    const owner = vmOwnerOf(server);
    if (state.page === 'cloudflare') {
      workspace.innerHTML = header('Cloudflare DNS','연결 및 DNS 관리 미리보기','',{page:'settings',label:'설정'}) + '<cloudflare-dns-demo></cloudflare-dns-demo>';
      refreshIcons();
      return;
    }
    if (state.page === 'settings') {
      workspace.innerHTML = header('설정',server.name,'',{page:'overview',label:'개요로 돌아가기'}) + `<div class="workspace-group console-settings">${settingsView(server)}</div>`;
      refreshIcons();
      return;
    }
    if (owner && owner.cluster.stoppedNodes.includes(owner.vm.host)) {
      workspace.innerHTML = header(server.name,'Ubuntu Server · VM '+owner.vm.id) + panel('물리 노드가 꺼져 있습니다',row(owner.vm.host,'이 노드를 다시 켜면 VM에 연결할 수 있습니다.',vmOwnerLink(server),'power-off'));
      refreshIcons();
      return;
    }
    if (allNodesOff(server) && !['overview','pve-nodes','pve-node','guests','detail','tasks','connection'].includes(state.page)) {
      workspace.innerHTML = header(navigationEntries[state.page]?.[0] || 'Proxmox VE',server.name,hostPowerButton(server)) + panel('모든 물리 노드가 꺼져 있습니다',row('연결 대기','노드를 켜면 이 화면을 사용할 수 있습니다.','','unplug'));
      refreshIcons();
      return;
    }
    switch (state.page) {
      case 'guests': case 'docker': workspace.innerHTML = listPage(server); break;
      case 'detail': workspace.innerHTML = getRecord() ? recordDetail(server, getRecord()) : listPage(server); break;
      case 'pve-node': workspace.innerHTML = nodeDetail(server); break;
      case 'services': workspace.innerHTML = header('서비스') + panel('서비스 목록',serviceRows(server)); break;
      case 'connection': workspace.innerHTML = connection(server); break;
      case 'ssh': workspace.innerHTML = header('SSH', server.address, action('power','전원','power','',true)) + terminalView(server.id, server.name, 'SSH 터미널'); break;
      case 'cleanup': workspace.innerHTML = cleanupView(server); break;
      default:
        if (server.kind === 'pve' && proxmoxWorkspace.hasPage(state.page)) workspace.innerHTML = proxmoxWorkspace.renderPage(state.page);
        else workspace.innerHTML = moduleView(server);
    }
    restoreTerminal(workspace);
    const chartPanel = workspace.querySelector('.chart-panel');
    if (chartPanel) syncMonitoringChart = bindChart(chartPanel,server);
    if (chartPanel && available()) {
      monitoringTimer = window.setInterval(() => {
        if (!document.hidden) refreshMonitoring(server);
      },Number(server.settings.interval)*1000);
    }
    refreshIcons();
  }

  let feedbackTimer;
  function feedback(message) {
    clearTimeout(feedbackTimer);
    notice.textContent = message;
    notice.hidden = !message;
    if (message) feedbackTimer = window.setTimeout(() => { notice.hidden = true; }, 2800);
  }

  function selectServer(id, page = 'overview') {
    if (!servers.some((entry) => entry.id === id) || (state.serverId === id && state.page === page)) return;
    if (state.serverId !== id) state.sidebarView = 'resources';
    Object.assign(state, { serverId: id, page, filter: 'all', detail: 'summary', recordId: null, nodeName: null });
    feedback('');
    render();
  }

  function applyAppearance() {
    try { localStorage.setItem(appearanceKey,JSON.stringify(appearance)); }
    catch { feedback('이 창에 적용했습니다. 브라우저 저장소를 사용할 수 없습니다.'); }
    // WebKit에서 목록과 터미널을 교체하면 읽던 위치와 입력 중인 내용이 사라집니다.
    root.dataset.theme = appearance.theme;
    root.dataset.density = appearance.density;
    renderToolbar(getServer());
    globalThis.lucide?.createIcons({root:document.getElementById('theme-trigger'), attrs:{width:16,height:16}});
    const form = workspace.querySelector('#hsm-appearance-form');
    if (form) {
      for (const [name,value] of Object.entries(appearance)) {
        const field = form.elements.namedItem(name);
        if (!field) continue;
        if (field.type === 'checkbox') field.checked = value;
        else field.value = value;
      }
    }
  }

  function logTask(label, detail, sourceNode) {
    const server = getServer();
    const target = getRecord();
    const node = server.kind === 'pve' ? target?.host || (state.page === 'pve-node' ? state.nodeName : '') : '';
    server.tasks.unshift({ label, detail, node:sourceNode ?? node, time: '방금' });
    feedback(`${label} (데모)`);
  }

  function field(label, name, options = '') {
    return `<label class="field">${label}<input name="${name}" ${options}></label>`;
  }

  function selectField(label, name, options, selected) {
    return `<label class="field">${label}<select name="${name}">${options.map(([value, text]) => `<option value="${escapeHTML(value)}" ${selected === value ? 'selected' : ''}>${escapeHTML(text)}</option>`).join('')}</select></label>`;
  }

  let submitDialog;
  function openDialog(title, description, fields, handler, button = '확인', danger = false) {
    submitDialog = handler;
    dialog.classList.remove('management-dialog','side-drawer');
    dialog.innerHTML = `<form id="hsm-dialog-form"><div><h2 id="hsm-dialog-title">${title}</h2>${description ? `<p>${description}</p>` : ''}</div>${fields}<div class="form-error" role="alert" hidden></div><div class="actions"><button class="action" type="button" data-close>취소</button><button class="action ${danger ? 'danger' : 'primary'}" type="button" data-submit>${button}</button></div></form>`;
    refreshIcons();
    if (!dialog.open) dialog.showModal();
  }

  function confirmText(expected) {
    return field(`확인을 위해 ${escapeHTML(expected)} 입력`, 'confirmation', 'required autocomplete="off"');
  }

  function reviewPower(command,names,impact,apply,subject = '컴퓨터') {
    const labels = {stop:['끌까요?','끄기'],restart:['재시작할까요?','재시작'],start:['켤까요?','켜기']};
    const [question,button] = labels[command];
    const targets = `<div class="host-power-impact"><strong>${names.map(escapeHTML).join(', ')}</strong><small>${escapeHTML(impact)}</small></div>`;
    openDialog(`${subject} ${names.length}대를 ${question}`,'전원 작업 재확인 · 데모',targets,apply,button,command !== 'start');
    dialog.querySelector('[data-close]').focus();
  }

  function reviewComputerPower(server,command) {
    const impact = {stop:'이 서버에서 실행 중인 서비스가 중단됩니다.',restart:'재시작하는 동안 서비스 연결이 끊깁니다.',start:'데모 서버를 켜고 서비스 연결을 다시 표시합니다.'};
    reviewPower(command,[server.name],impact[command],() => {
      if (command === 'start' ? !server.down : !available()) throw new Error('현재 전원 상태에서 이 작업을 할 수 없습니다.');
      server.down = command === 'stop';
      const label = {stop:'종료',restart:'재시작',start:'켜기'}[command];
      logTask(`${server.name} ${label}`,server.address);
    },server.guest ? '가상 머신' : '컴퓨터');
  }

  function checkConfirmation(form, expected) {
    if (form.get('confirmation')?.trim() !== expected) throw new Error(`${expected}을 입력해 주세요.`);
  }

  function addServer() {
    const labels = {ubuntu:'Ubuntu Server · 독립 호스트',linux:'기타 Linux · Debian, Fedora 등',ssh:'일반 SSH 컴퓨터 · macOS, Windows 등'};
    const fields = selectField('기기 유형','kind',Object.entries(hostTypes).map(([id,label]) => [id,labels[id] || label]))
      + field('기기 이름','name','required maxlength="32" placeholder="예: 작업실 데스크톱"')
      + field('직접 연결 주소','address','required maxlength="100" placeholder="예: desktop.local 또는 192.168.0.30"')
      + '<label class="check" id="hsm-docker-toggle"><input type="checkbox" name="docker" checked> Docker가 설치되어 있음</label>';
    openDialog('서버 추가','서버 또는 데스크톱의 유형과 주소를 등록합니다.',fields,(form) => {
      const name = form.get('name').trim();
      const address = form.get('address').trim();
      if (!name || !address) throw new Error('서버 이름과 연결 주소를 입력해 주세요.');
      const kind = form.get('kind');
      if (!Object.hasOwn(hostTypes,kind)) throw new Error('기기 유형을 선택해 주세요.');
      const entry = createServer({ id: `added-${servers.length}`, kind, name, address, docker: kind !== 'pve' && form.has('docker') });
      servers.push(entry);
      selectServer(entry.id);
      feedback(`${name} 등록 · 데모`);
    },'등록');
  }

  function createGuest(clone = false) {
    const server = getServer();
    const record = clone ? getRecord() : null;
    const nextId = Math.max(100, ...server.records.map((entry) => Number(entry.id))) + 1;
    const fields = (clone ? '' : selectField('유형','kind',[['VM','QEMU VM'],['LXC','LXC 컨테이너']]))
      + field('이름','name',`required maxlength="35" ${clone ? `value="${escapeHTML(`${record.name}-copy`)}"` : 'placeholder="예: ubuntu-lab"'}`)
      + `<div class="field-pair">${field('ID','id',`required type="number" min="100" max="999999999" value="${nextId}"`)}${selectField('노드','node',server.nodes.filter((node) => !server.stoppedNodes.includes(node.name)).map((node) => [node.name,node.name]))}</div>`
      + (clone ? '' : hardwareFields(server,null));
    openDialog(clone ? '게스트 복제' : 'VM·LXC 만들기', clone ? '원본 게스트와 별도의 리소스로 추가합니다.' : '클러스터에 새 게스트 구성을 등록합니다.', fields, (form) => {
      const id = form.get('id');
      const name = form.get('name').trim();
      if (!name || server.records.some((entry) => entry.id === id)) throw new Error('사용 중인 ID인지 확인하고 이름을 입력해 주세요.');
      if (!form.get('node')) throw new Error('실행 중인 노드를 선택해 주세요.');
      const hardware = record ? { memory:record.memory, cores:record.cores, disk:record.disk, bridge:record.bridge, media:record.media, cloudInit:record.cloudInit } : readHardware(form);
      server.records.push({ id, name, kind: record?.kind || form.get('kind'), host: form.get('node'), run: false, cpu: 0, ...hardware, snapshots: [], backups: [] });
      Object.assign(state, { recordId: id, page: 'detail', detail: 'summary' });
      logTask(`${id} ${clone ? '복제' : '생성'}`, name);
    },clone ? '복제' : '만들기');
  }

  function hardwareFields(server, record) {
    const config = proxmoxWorkspace.configuration(server);
    const bridge = record?.bridge || 'vmbr0';
    const interfaces = [...new Set([bridge, ...config.interfaces.map((item) => item.name), ...config.networks.map((item) => item.name)])];
    const media = [['','미디어 선택 안 함'],...config.media.map((item) => [item.name,item.name])];
    if (record?.media) media.sort(([a],[b]) => (b === record.media) - (a === record.media));
    return `<div class="field-pair">
      ${field('vCPU','cores',`required type="number" min="1" max="64" value="${record?.cores ?? 2}"`)}
      ${field('메모리 (GB)','memory',`required type="number" min="1" max="256" value="${record?.memory ?? 4}"`)}
      ${field('디스크 (GB)','disk',`required type="number" min="4" max="4096" value="${record?.disk ?? 32}"`)}
      ${selectField('네트워크','bridge',interfaces.map((item) => [item,item]))}
    </div>${selectField('ISO 또는 템플릿','media',media)}${record?.kind === 'LXC' ? '' : field('Cloud-Init 사용자','cloudInit',`maxlength="32" value="${escapeHTML(record?.cloudInit)}"`)}`;
  }

  function readHardware(form) {
    return { cores:Number(form.get('cores')), memory:Number(form.get('memory')), disk:Number(form.get('disk')), bridge:form.get('bridge'), media:form.get('media'), cloudInit:form.get('cloudInit') || '' };
  }

  function recordPower(command,record = getRecord(),vm = null) {
    const server = getServer();
    const docker = record?.kind === 'Docker';
    const host = vm ? vm.dockerHost : server;
    if (!record || !host?.records.includes(record)) return;
    const label = { 'record-start':'시작', 'record-stop':docker ? '중지' : '종료', 'record-restart':'재시작' }[command];
    const context = docker ? (vm ? `VM ${vm.id} ${vm.name}` : server.name) : record.host;
    const unavailable = docker ? containerPowerUnavailable(server,vm) : '';
    if (unavailable) { feedback(unavailable); return; }
    const run = command !== 'record-stop';
    function applyPower() {
      const blocked = docker && containerPowerUnavailable(server,vm);
      if (blocked) throw new Error(blocked);
      if (!host.records.includes(record) || (command !== 'record-restart' && record.run === run)) return;
      record.run = run;
      record.paused = false;
      logTask(`${record.name} ${label}`,context);
    }
    if (command === 'record-start') {
      applyPower();
      render();
      return;
    }
    const description = docker ? `${escapeHTML(context)} · ${escapeHTML(record.name)}` : `${escapeHTML(record.name)}에 ${label} 요청을 보냅니다.`;
    openDialog(docker ? `컨테이너 ${label}` : `${label} 확인`,description,'',applyPower,label,docker && !run);
  }

  function saveGuestBackup(server,record,name,storage) {
    if (!record) throw new Error('백업할 게스트를 선택해 주세요.');
    if (storage === 'nas-backup' && record.id === '102') {
      if (server.backupFree < 18) throw new Error('nas-backup에 18 GiB가 필요합니다. 오래된 백업을 먼저 정리해 주세요.');
      server.backupFree -= 18;
      record.backupIssue = false;
    }
    record.backups.unshift({ name, date:'방금' });
    logTask(`${record.kind} ${record.id} 백업 완료`,storage);
  }

  function storageAction(command, index) {
    const record = getRecord();
    const snapshot = command.endsWith('snapshot');
    const restore = command.startsWith('restore');
    const label = snapshot ? '스냅샷' : '백업';
    const records = snapshot ? record.snapshots : record.backups;
    if (restore) {
      const entry = records[index];
      openDialog(`${label} 복원`, `${escapeHTML(record.name)}을(를) ${escapeHTML(entry.name)} 시점으로 복원합니다.`,confirmText('복원'),(form) => {
        checkConfirmation(form,'복원');
        logTask(`${record.id} ${label} 복원`, entry.name);
      },'복원',true);
      return;
    }
    openDialog(`${label} 만들기`, `${escapeHTML(record.name)}의 현재 구성을 보관합니다.`,field(`${label} 이름`,'name','required maxlength="35"'),(form) => {
      const name = form.get('name').trim();
      if (!name) throw new Error('이름을 입력해 주세요.');
      if (!snapshot) { saveGuestBackup(getServer(),record,name,'nas-backup'); return; }
      records.unshift({ name, date: '방금' });
      logTask(`${record.id} ${label} 생성`, name);
    },'만들기');
  }

  function searchResults(query = '') {
    const server = getServer();
    const pages = managementSections(server).flatMap(({label,items}) => items.map((key) => {
      const [name,graphic] = navigationEntries[key];
      return { name, graphic, attribute: navigationTarget(key), category: label || '메뉴' };
    }));
    const resources = [
      ...server.nodes.map((node) => ({ name: node.name, graphic:'server', attribute: `data-node="${escapeHTML(node.name)}"`, category:'노드' })),
      ...server.records.map((record) => ({ name: record.name, graphic: kindIcon(record), attribute: `data-record="${escapeHTML(record.id)}"`, category: record.kind, id: record.id }))
    ];
    const keyword = query.trim().toLocaleLowerCase('ko-KR');
    const matches = [...pages,...resources].filter((item) => !keyword || `${item.name} ${item.category} ${item.id || ''}`.toLocaleLowerCase('ko-KR').includes(keyword)).slice(0,7);
    return matches.map((item) => `<button type="button" class="nav-button" data-search-hit ${item.attribute}>${icon(item.graphic)}<span>${escapeHTML(item.name)}</span><small>${item.category}</small></button>`).join('')
      || '<p class="empty">검색 결과가 없습니다.</p>';
  }

  function openSearch() {
    dialog.classList.remove('management-dialog','side-drawer');
    dialog.innerHTML = `<div class="panel-head"><h2 id="hsm-dialog-title">통합 검색</h2><button type="button" class="text-button" data-close>닫기</button></div><label class="field"><input id="hsm-search-query" type="search" aria-label="메뉴와 리소스 검색" placeholder="메뉴, VM 이름 또는 ID" maxlength="70" autocomplete="off"></label><div class="search-results" id="hsm-search-results">${searchResults()}</div>`;
    refreshIcons();
    if (!dialog.open) dialog.showModal();
    document.getElementById('hsm-search-query').focus();
  }

  function openNavigationMenu(resources = false) {
    const server = getServer();
    const title = resources ? '서버 리소스' : '관리 메뉴';
    const entries = resources ? `${serverPicker(server)}<div class="resource-tree">${environmentTree(server)}</div><div class="actions">${action('add','서버 추가','plus')}</div>` : sectionNavigation(server,false);
    dialog.classList.remove('side-drawer');
    dialog.classList.add('management-dialog');
    dialog.innerHTML = `<header class="management-heading"><div><h2 id="hsm-dialog-title">${title}</h2><p>${escapeHTML(server.name)}</p></div><button type="button" class="action" data-close autofocus>닫기</button></header><nav class="management-menu" aria-label="${title}">${entries}</nav>`;
    refreshIcons();
    if (!dialog.open) dialog.showModal();
  }

  function showDrawer(title, content) {
    dialog.classList.remove('management-dialog');
    dialog.classList.add('side-drawer');
    dialog.innerHTML = `<header class="drawer-head"><h2 id="hsm-dialog-title">${escapeHTML(title)}</h2><button type="button" class="icon-button" data-close aria-label="닫기" autofocus>${icon('x')}</button></header><div class="drawer-content">${content}</div>`;
    refreshIcons();
    if (!dialog.open) dialog.showModal();
  }

  function backupLog(server) {
    const record = server.records.find((item) => item.id === '102');
    const target = record ? `VM 102 ${escapeHTML(record.name)}` : 'VM 102';
    showDrawer('작업 상세',`<div class="drawer-title">${statusLabel('실패','down')}<h3>${target} 백업</h3></div>
      ${row('시작','오늘 03:00',value('2분 47초'))}${row('실행 노드','pve-02',value('nas-backup'))}${row('작업 ID','vzdump-102-0300')}
      <h3>작업 로그</h3><pre class="task-log">03:00:04  VM 102 백업 시작\n03:00:07  nas-backup 아카이브 생성\n03:02:51  <em>ERROR: No space left on device</em>\n03:02:51  작업 실패</pre>
      <p>실패 당시 남은 공간은 2.1 GiB였고, 백업에 필요한 공간은 약 18 GiB였습니다.</p>
      <div class="actions">${record ? `<button class="action primary" type="button" data-record="102" data-target-detail="backups">${target} 열기</button>` : ''}
      ${pageAction('pve-storage','nas-backup 저장소 보기')}${record?.backupIssue ? action('retry-job','다시 시도',null,'',true) : ''}</div>`);
  }

  function shellDrawer(server,node) {
    const target = node || server;
    const account = node ? 'root' : 'admin';
    const name = target.name;
    const key = `drawer/${server.id}/${name}`;
    const title = node ? '노드 셸' : 'SSH 터미널';
    showDrawer(title,terminalView(key,`${account}@${name}`,title) + row('연결 경로',target.address,value(node?.route || routeInfo().text)));
    restoreTerminal(dialog);
  }

  function pruneDialog(server) {
    const candidates = cleanupCandidates(server);
    const total = candidates.reduce((sum,item) => sum + item.size,0).toFixed(1);
    if (!candidates.length) { showDrawer('Docker 정리','<p>정리할 항목이 없습니다.</p>'); return; }
    openDialog('Docker 정리',escapeHTML(server.name),candidates.map((item) => row(item.name,item.type,value(`${item.size} GB`))).join('')+row('합계','예상 확보 용량',value(`${total} GB`)),() => {
      applyCleanup(server,candidates);
      logTask('Docker 정리',`${total} GB 확보`);
    },`${total} GB 정리`,true);
  }

  function dnsDialog(server, index) {
    const existing = index == null ? null : server.dns[index];
    const types = ['A','AAAA','CNAME','MX','TXT'];
    const choices = existing ? [existing.type, ...types.filter((type) => type !== existing.type)] : types;
    const fields = field('호스트 이름','name',`required maxlength="90" value="${escapeHTML(existing?.name)}"`)
      + selectField('유형','type',choices.map((type) => [type,type]))
      + field('값','value',`required maxlength="120" value="${escapeHTML(existing?.value)}"`)
      + field('TTL (초)','ttl',`required type="number" min="60" max="86400" value="${existing?.ttl ?? 300}"`);
    openDialog(existing ? 'DNS 레코드 편집' : 'DNS 레코드 추가','',fields,(form) => {
      const name = form.get('name').trim();
      const value = form.get('value').trim();
      if (!name || !value) throw new Error('호스트 이름과 값을 입력해 주세요.');
      const record = { name, type: form.get('type'), value, ttl: Number(form.get('ttl')) };
      if (existing) server.dns[index] = record;
      else server.dns.push(record);
      logTask(existing ? 'DNS 레코드 편집' : 'DNS 레코드 추가',name);
    },'저장');
  }

  function operation(command, entry) {
    const server = getServer();
    const record = getRecord();
    const number = Number(entry);
    if (command === 'pve-shell') {
      const node = server.nodes[number];
      if (node && available() && !server.stoppedNodes.includes(node.name)) shellDrawer(server,node);
      return;
    }
    if (command.startsWith('pve-')) {
      if (server.kind === 'pve') proxmoxWorkspace.handle(command,entry);
      return;
    }
    switch (command) {
      case 'add': addServer(); break;
      case 'search': openSearch(); break;
      case 'theme':
        appearance.theme = appearance.theme === 'dark' || (appearance.theme === 'system' && matchMedia('(prefers-color-scheme: dark)').matches) ? 'light' : 'dark';
        applyAppearance(); document.getElementById('theme-trigger').focus({preventScroll:true}); break;
      case 'reset-appearance':
        Object.assign(appearance,defaultAppearance);
        applyAppearance(); workspace.querySelector('[data-open="reset-appearance"]')?.focus(); break;
      case 'attention':
        state.page = 'overview'; state.sidebarView = 'resources'; render();
        (workspace.querySelector('.attention') || workspace.querySelector('h1'))?.scrollIntoView({block:'start'});
        break;
      case 'failure-log': backupLog(server); break;
      case 'shell-drawer': shellDrawer(server); break;
      case 'prune-dialog': pruneDialog(server); break;
      case 'reconnect': server.route='lan'; if (server.guest) server.down=false; render(); feedback('로컬 네트워크 연결 확인 · 데모'); break;
      case 'retry-job': {
        const target = server.records.find((item) => item.backupIssue);
        if (!target || !available()) break;
        if (dialog.open) dialog.close();
        if (server.backupFree < 18) {
          openDialog('백업 공간 부족',`nas-backup · ${server.backupFree.toFixed(1)} GiB 남음`,row('필요한 공간','약 18 GiB'),() => { state.page='pve-storage'; },'저장소 보기');
        } else {
          saveGuestBackup(server,target,'재시도 백업','nas-backup');
          render();
        }
        break;
      }
      case 'free-backups':
        openDialog('오래된 백업 정리','nas-backup',row('보존 기간이 지난 아카이브','데모 백업 2개',value('64 GiB')),() => {
          if (!server.archivesPruned) {server.backupFree+=64; server.archivesPruned=true; logTask('백업 저장소 정리','64 GiB 확보');}
        },'64 GiB 정리',true);
        break;
      case 'management-menu': openNavigationMenu(); break;
      case 'resource-menu': openNavigationMenu(true); break;
      case 'refresh':
        refreshMonitoring(server);
        feedback('데모 스냅샷을 갱신했습니다.');
        break;
      case 'create': createGuest(); break;
      case 'clone': createGuest(true); break;
      case 'verify': feedback(`${server.name} · ${routeInfo().text} · 데모 연결 확인`); break;
      case 'record-start': case 'record-stop': case 'record-restart': recordPower(command); break;
      case 'record-pause': case 'record-resume':
        record.paused = command === 'record-pause';
        logTask(`${record.id} ${record.paused ? '일시 중지' : '재개'}`,record.name);
        render();
        break;
      case 'record-force-stop':
        openDialog('게스트 강제 종료',escapeHTML(record.name),confirmText('종료'),(form) => {
          checkConfirmation(form,'종료');
          record.run = false;
          record.paused = false;
          logTask(`${record.id} 강제 종료`,record.name);
        },'종료',true);
        break;
      case 'record-template':
        openDialog('템플릿 변환',escapeHTML(record.name),confirmText('변환'),(form) => {
          checkConfirmation(form,'변환');
          record.template = true;
          logTask(`${record.id} 템플릿 변환`,record.name);
        },'변환');
        break;
      case 'snapshot': case 'backup': case 'restore-snapshot': case 'restore-backup': storageAction(command, Number(entry)); break;
      case 'migrate':
        openDialog('마이그레이션', `${escapeHTML(record.name)}을(를) 옮길 노드를 선택합니다.`,selectField('대상 노드','node',server.nodes.filter((node) => node.name !== record.host && !server.stoppedNodes.includes(node.name)).map((node) => [node.name,node.name])),(form) => {
          if (!form.get('node')) throw new Error('사용할 수 있는 대상 노드가 없습니다.');
          record.host = form.get('node');
          logTask(`${record.id} 마이그레이션`, record.host);
        },'이동');
        break;
      case 'hardware':
        openDialog('구성 편집',escapeHTML(record.name),hardwareFields(server,record),(form) => {
          Object.assign(record,readHardware(form));
          logTask(`${record.id} 구성 변경`, record.host);
        },'저장');
        break;
      case 'remove-guest':
        openDialog('게스트 삭제', `${escapeHTML(record.name)}과(와) 연결된 가상 디스크를 삭제합니다.`,confirmText('삭제'),(form) => {
          checkConfirmation(form,'삭제');
          server.records = server.records.filter((item) => item.id !== record.id);
          Object.assign(state,{ page:'guests', recordId:null, filter:'all' });
          logTask(`${record.id} 삭제`, record.name);
        },'삭제',true);
        break;
      case 'restart-service': {
        const service = server.services[number];
        openDialog('서비스 재시작',escapeHTML(service.name),'',() => {
          service.status = 'up';
          logTask('서비스 재시작',service.name);
        },'재시작');
        break;
      }
      case 'add-dns': dnsDialog(server,null); break;
      case 'edit-dns': dnsDialog(server,number); break;
      case 'mail-retry':
        logTask('메일 전송 다시 시도',`${server.mailQueue}건`);
        server.mailQueue = 0;
        for (const service of server.services) {
          if (service.name === 'Postfix') service.status = 'up';
        }
        render();
        break;
      case 'add-db':
        openDialog('데이터베이스 추가','',field('이름','name','required maxlength="32"')+selectField('엔진','engine',[['PostgreSQL','PostgreSQL'],['SQLite','SQLite']]),(form) => {
          const name = form.get('name').trim();
          if (!name || server.databases.some((item) => item.name === name)) throw new Error('사용 중이지 않은 이름을 입력해 주세요.');
          server.databases.push({ name, engine: form.get('engine'), detail: '0 MB' });
          logTask('데이터베이스 추가',name);
        },'추가');
        break;
      case 'backup-db':
        openDialog('데이터베이스 백업',escapeHTML(server.databases[number].name),'',() => {
          logTask('데이터베이스 백업',server.databases[number].name);
        },'백업');
        break;
      case 'read-alert':
        server.alerts[number].read = true;
        feedback('알림을 확인 처리했습니다.');
        render();
        break;
      case 'thresholds': {
        const fields = `<div class="field-pair">${field('CPU (%)','cpu',`required type="number" min="1" max="100" value="${server.thresholds.cpu}"`)}${field('스토리지 (%)','disk',`required type="number" min="1" max="100" value="${server.thresholds.disk}"`)}</div>`;
        openDialog('알림 기준 편집','',fields,(form) => {
          server.thresholds = { cpu: Number(form.get('cpu')), disk: Number(form.get('disk')) };
          logTask('모니터링 기준 변경',`CPU ${server.thresholds.cpu}% · 스토리지 ${server.thresholds.disk}%`);
        },'저장');
        break;
      }
      case 'summarize': {
        const warning = server.services.filter((service) => service.status === 'warn').length;
        const unread = server.alerts.filter((item) => !item.read).length;
        server.summary = `데모 요약 · 서비스 ${server.services.length}개 중 ${warning}개 주의, 미확인 알림 ${unread}건입니다. 최근 작업은 ‘${server.tasks[0].label}’입니다.`;
        render();
        break;
      }
      case 'toggle-rule': {
        const rule = server.rules[number];
        rule.active = !rule.active;
        logTask(rule.active ? '자동화 켜기' : '자동화 끄기',rule.name);
        render();
        break;
      }
      case 'add-rule':
        openDialog('자동화 규칙 추가','',field('규칙 이름','name','required maxlength="45"')+selectField('조건','trigger',[[`CPU ${server.thresholds.cpu}% 초과 · 5분`,`CPU ${server.thresholds.cpu}% 초과 · 5분`],['매일 09:00','매일 09:00'],['서비스 상태 변경','서비스 상태 변경']]),(form) => {
          const name = form.get('name').trim();
          if (!name) throw new Error('규칙 이름을 입력해 주세요.');
          server.rules.push({ name, trigger: form.get('trigger'), active: true });
          logTask('자동화 규칙 추가',name);
        },'추가');
        break;
      case 'preferences': {
        const values = [server.settings.interval, ...['5','10','30','60'].filter((value) => value !== server.settings.interval)];
        const fields = selectField('갱신 간격','interval',values.map((value) => [value,`${value}초`]))
          + `<label class="check"><input type="checkbox" name="alerts" ${server.settings.alerts ? 'checked' : ''}> 상태 알림 표시</label>`;
        openDialog('기기별 설정',`${escapeHTML(server.name)} · 현재 데모 세션에 적용`,fields,(form) => {
          server.settings = { interval: form.get('interval'), alerts: form.has('alerts') };
          logTask('설정 변경',server.name);
        },'저장');
        break;
      }
      case 'power': {
        if (server.kind === 'pve') {
          if (!hostPowerDisabled(server)) proxmoxWorkspace.openHostPower(server,server.nodes[number]);
          break;
        }
        if (!available()) break;
        openDialog('서버 전원',escapeHTML(server.name),selectField('작업','power',[['restart','재시작'],['stop','끄기']]),(form) => reviewComputerPower(server,form.get('power')),'대상 확인');
        break;
      }
      case 'shutdown': {
        if (server.kind === 'pve') {
          if (!hostPowerDisabled(server) && (entry === undefined || server.nodes[number])) proxmoxWorkspace.openHostPower(server,server.nodes[number],true);
        } else if (!server.guest && available()) reviewComputerPower(server,'stop');
        break;
      }
      case 'wake-computer':
        if (server.kind !== 'pve' && !server.guest && server.down) reviewComputerPower(server,'start');
        break;
    }
  }

  root.addEventListener('click', (event) => {
    if (event.target.matches('.terminal-screen') && !window.getSelection()?.toString()) {
      event.target.querySelector('input')?.focus({preventScroll:true});
    }
    const button = event.target.closest('button');
    if (!button || !root.contains(button) || button.disabled) return;
    const data = button.dataset;
    if ('terminalExpand' in data) { toggleTerminalScreen(button.closest('.terminal')); return; }
    if (data.open === 'switch-server') { openServerPicker(dialog.contains(button)); return; }
    if ('pickerBack' in data) { returnToServerMenu(); return; }
    if (data.chooseServer) {
      dialog.close();
      if (data.chooseServer !== state.serverId) {
        selectServer(data.chooseServer);
        window.scrollTo(0,0);
      }
      const desktop = root.querySelector('.rail .server-picker');
      const trigger = desktop?.getClientRects().length ? desktop : root.querySelector('#hsm-phone-nav [data-open="switch-server"]');
      trigger?.focus({preventScroll:true});
      return;
    }
    if ('close' in data) { dialog.close(); return; }
    if (data.sidebarView) {
      state.sidebarView = data.sidebarView;
      renderSidebar(getServer());
      refreshIcons();
      root.querySelector(`[data-sidebar-view="${data.sidebarView}"]`)?.focus({preventScroll:true});
      return;
    }
    if (data.treeToggle || data.dockerToggle) {
      const server = getServer();
      if (data.dockerToggle) {
        const vm = server.records.find((item) => item.id === data.dockerToggle);
        if (!vm?.dockerHost || dockerUnavailable(server,vm)) return;
        if (expandedDocker.has(vm)) expandedDocker.delete(vm);
        else expandedDocker.add(vm);
      } else {
        const key = nodeKey(server,data.treeToggle);
        if (collapsedNodes.has(key)) collapsedNodes.delete(key);
        else collapsedNodes.add(key);
      }
      const inDialog = dialog.contains(button);
      if (inDialog) dialog.querySelector('.resource-tree').innerHTML = environmentTree(server);
      renderSidebar(server);
      refreshIcons();
      const navigation = inDialog ? dialog : document.getElementById('hsm-rail');
      const toggle = data.dockerToggle ? 'data-docker-toggle' : 'data-tree-toggle';
      navigation.querySelector(`[${toggle}="${CSS.escape(button.getAttribute(toggle))}"]`)?.focus({preventScroll:true});
      return;
    }
    const fromSidebar = button.closest('.rail-navigation');
    const fromDialog = Boolean(button.closest('.management-menu,.drawer-content')) || ('searchHit' in data);
    if ('submit' in data && button.form) { submitForm(button.form); return; }
    if (fromDialog) dialog.close();
    if (data.containerPower) {
      const server = getServer();
      const vm = data.ownerVm ? server.records.find((item) => item.id === data.ownerVm) : null;
      const host = data.ownerVm ? vm?.dockerHost : server;
      const container = host?.records.find((item) => item.kind === 'Docker' && item.id === data.containerId);
      if (container) recordPower(`record-${data.containerPower}`,container,vm);
      return;
    }
    if (data.vmContainer) { inspectVmContainer(data.ownerVm,data.vmContainer); return; }
    if (data.open) { operation(data.open, data.entry); return; }
    if (data.server) {
      selectServer(data.server,data.targetPage || 'overview');
      window.scrollTo(0,0);
      if (!data.record) return;
    }
    if (data.section) {
      state.page = 'overview'; state.sidebarView = 'resources'; render();
      const section = workspace.querySelector(`[data-overview-section="${CSS.escape(data.section)}"]`);
      if (section) { section.tabIndex = -1; section.focus({preventScroll:true}); section.scrollIntoView({block:'start'}); }
      return;
    }
    if (data.page) {
      state.sidebarView = data.page === 'overview' ? 'resources' : 'management';
      Object.assign(state, { page:data.page, filter:'all', recordId:null, detail:'summary' });
      feedback('');
    }
    if (data.range) state.range = data.range;
    if (data.filter) state.filter = data.filter;
    if (data.detail) state.detail = data.detail;
    if (data.node) {
      state.sidebarView = 'resources';
      Object.assign(state, { nodeName:data.node, page:'pve-node', recordId:null });
      feedback('');
    }
    if (data.record) {
      Object.assign(state, { recordId: data.record, page: 'detail', detail: data.targetDetail || 'summary' });
      const record = getRecord();
      if (getServer().kind === 'pve') state.sidebarView = 'resources';
      if (record) collapsedNodes.delete(nodeKey(getServer(),record.host));
    }
    const navigation = data.page || data.node || data.record;
    if (navigation || data.range || data.filter || data.detail) render();
    if (data.filter) workspace.querySelector('[data-filter][aria-pressed="true"]')?.focus({preventScroll:true});
    if (navigation) {
      window.scrollTo(0,0);
      if (fromSidebar) {
        root.querySelector('.rail-navigation [aria-current="page"]')?.focus({preventScroll:true});
      } else if (fromDialog || data.node || data.record) {
        const heading = workspace.querySelector('h1');
        if (heading) {
          heading.tabIndex = -1;
          heading.focus({preventScroll:true});
        }
      }
    }
  });

  root.addEventListener('change', (event) => {
    const { id, value } = event.target;
    if (event.target.form?.id === 'hsm-appearance-form') {
      const {name,type,checked} = event.target;
      if (!Object.hasOwn(defaultAppearance,name)) return;
      appearance[name] = type === 'checkbox' ? checked : value;
      applyAppearance();
      workspace.querySelector('#hsm-appearance-form').elements[name].focus({preventScroll:true});
      return;
    }
    if (id === 'hsm-scenario') {
      getServer().route = value;
      if (getServer().guest && getServer().route !== 'offline') getServer().down = false;
      render();
      document.getElementById(id)?.focus();
    }
    if (event.target.name === 'kind') {
      const dockerToggle = document.getElementById('hsm-docker-toggle');
      if (dockerToggle) dockerToggle.hidden = event.target.value === 'pve';
    }
  });

  root.addEventListener('input', (event) => {
    if (event.target.id !== 'hsm-search-query') return;
    document.getElementById('hsm-search-results').innerHTML = searchResults(event.target.value);
    refreshIcons();
  });

  function submitForm(element) {
    if (!element.reportValidity()) return;
    const formId = element.getAttribute('id');
    const form = new FormData(element);
    if (formId === 'hsm-dialog-form') {
      try {
        submitDialog(form);
        if (!dialog.contains(element)) return;
        dialog.close();
        render();
      } catch (error) {
        const message = dialog.querySelector('.form-error');
        message.hidden = false;
        message.textContent = error.message;
      }
    }
    if (formId === 'hsm-cleanup-form') {
      const ids = form.getAll('cleanup');
      if (!ids.length) { feedback('정리할 항목을 선택해 주세요.'); return; }
      openDialog('Docker 정리',`선택한 ${ids.length}개 항목을 삭제합니다.`,confirmText('삭제'),(values) => {
        checkConfirmation(values,'삭제');
        const server = getServer();
        applyCleanup(server,cleanupCandidates(server).filter((item) => ids.includes(item.id)));
        logTask(`Docker ${ids.length}개 정리`, server.name);
      },'삭제',true);
    }
    if (formId === 'hsm-terminal-form') {
      const command = form.get('command')?.trim();
      if (!command) return;
      const server = getServer();
      const output = { help:server.docker ? 'help · uptime · docker ps · clear' : 'help · uptime · clear', uptime:'데모 측정 · 부하 평균 0.68, 0.59, 0.71' };
      if (server.docker) output['docker ps'] = ['NAMES              STATUS',...server.records.filter((item) => item.run).map((item) => `${item.name.padEnd(18)} Up`)].join('\n');
      const terminal = element.closest('.terminal');
      const session = terminalSessions.get(terminal.dataset.session);
      const transcript = terminal.querySelector('pre');
      if (command === 'clear') {
        Object.assign(session,{entries:[],count:0,bytes:0});
        transcript.replaceChildren();
      } else {
        const entry = terminalEntry([`$ ${command}`,Object.hasOwn(output,command) ? output[command] : '데모 명령 목록을 보려면 help를 입력하세요.']);
        appendTerminalEntry(session,entry,transcript,element.querySelector('.terminal-prompt').textContent);
      }
      session.top = null;
      const screen = transcript.closest('.terminal-screen');
      screen.scrollTop = screen.scrollHeight;
      element.reset();
      element.elements.command.focus();
    }
  }

  dialog.addEventListener('cancel', (event) => {
    if (dialog.querySelector('[data-picker-back]')) {
      event.preventDefault();
      returnToServerMenu();
    }
  });

  dialog.addEventListener('click', (event) => {
    if (event.target !== dialog) return;
    if (!dialog.classList.contains('side-drawer') && !dialog.querySelector('.server-switch')) return;
    const rect = dialog.getBoundingClientRect();
    if (event.clientX >= rect.left && event.clientX <= rect.right && event.clientY >= rect.top && event.clientY <= rect.bottom) return;
    if (dialog.querySelector('[data-picker-back]')) returnToServerMenu();
    else dialog.close();
  });

  root.addEventListener('keydown', (event) => {
    const input = event.target;
    if (input.matches('[data-choose-server]') && ['ArrowDown','ArrowUp','Home','End'].includes(event.key)) {
      event.preventDefault();
      const choices = [...dialog.querySelectorAll('[data-choose-server]')];
      const index = choices.indexOf(input);
      const next = { Home:0, End:choices.length-1, ArrowDown:(index+1)%choices.length, ArrowUp:(index+choices.length-1)%choices.length };
      choices[next[event.key]].focus();
      return;
    }
    if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'k') {
      if (input.closest('.terminal-overlay,.terminal:fullscreen')) return;
      event.preventDefault();
      openSearch();
      return;
    }
    if (input.id === 'hsm-search-query' && event.key === 'Enter' && !event.isComposing) {
      event.preventDefault();
      dialog.querySelector('[data-search-hit]')?.click();
      return;
    }
    if (event.key !== 'Enter' || event.isComposing || input.tagName !== 'INPUT' || input.type === 'checkbox' || !input.form) return;
    event.preventDefault();
    submitForm(input.form);
  });

  root.addEventListener('submit', (event) => {
    event.preventDefault();
    submitForm(event.target);
  });

  const proxmoxWorkspace = window.createProxmoxWorkspace({
    getServer, state, header, panel, row, chip, value, action, entryAction, field, selectField,
    openDialog, confirmText, checkConfirmation, logTask, render, terminalView, taskRows, escapeHTML, saveGuestBackup, hostPowerButton, reviewPower
  });
  render();
  workspace.removeAttribute('aria-busy');
})();
