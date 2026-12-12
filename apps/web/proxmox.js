window.createProxmoxWorkspace = function createProxmoxWorkspace(context) {
  const { getServer, state, header, panel, row, chip, value, action, entryAction, field, selectField, openDialog, confirmText, checkConfirmation, logTask, render, terminalView, taskRows, escapeHTML, saveGuestBackup, hostPowerButton, reviewPower } = context;
  const titles = {
    'pve-nodes':'노드', 'pve-cluster':'클러스터', 'pve-backups':'백업·복구',
    'pve-storage':'스토리지', 'pve-network':'네트워크·방화벽', 'pve-access':'사용자·권한'
  };

  function configuration(server) {
    server.proxmox ??= {
      backups: [{ name:'일일 백업', schedule:'매일 03:00', storage:'nas-backup', enabled:true }],
      storage: [
        { name:'local-lvm', kind:'LVM-thin', content:'VM 디스크 · 컨테이너', usage:'380 / 640 GB' },
        { name:'local', kind:'Directory', content:'ISO · LXC 템플릿', usage:'62 / 160 GB' },
        { name:'nas-backup', kind:'NFS', content:'백업', usage:'2.0 TiB' }
      ],
      media: [{ name:'ubuntu-server.iso', kind:'ISO', storage:'local' }, { name:'debian-standard.tar.zst', kind:'LXC 템플릿', storage:'local' }],
      interfaces: [{ name:'vmbr0', address:'192.168.0.11/24', kind:'Linux Bridge' }],
      networks: [{ name:'lab', vlan:'30', zone:'vlan-zone' }],
      firewallEnabled: true,
      firewall: [{ direction:'IN', protocol:'TCP', port:'8006', policy:'ACCEPT', source:'192.0.2.0/24' }],
      ha: [{ guest:'102', policy:'started', group:'기본' }],
      replication: [{ guest:'103', destination:'pve-02', schedule:'매일 02:30' }],
      ceph: [],
      users: [{ name:'monitor@pve', group:'monitoring', role:'PVEAuditor' }, { name:'ops@pve', group:'operators', role:'PVEVMAdmin' }],
      tokens: [{ name:'monitor-readonly', role:'PVEAuditor', user:'monitor@pve' }],
      permissions: [{ path:'/vms/102', subject:'ops@pve', role:'PVEVMAdmin' }]
    };
    return server.proxmox;
  }

  function section(title, body, buttons = '') {
    return `<div class="pve-section">${panel(title,body,buttons)}</div>`;
  }

  function group(...sections) {
    return `<div class="pve-columns">${sections.join('')}</div>`;
  }

  function rows(items, formatter) {
    return items.length ? items.map(formatter).join('') : '<p class="muted">등록된 항목이 없습니다.</p>';
  }

  function openHostPower(server,pinnedNode,directShutdown = false) {
    const choices = [['start','켜기','power'],['restart','재시작','rotate-cw'],['stop','종료','power-off']];
    const scope = pinnedNode ? [[pinnedNode.name,pinnedNode.name]] : [
      ['',`전체 물리 노드 (${server.nodes.length}대)`], ...server.nodes.map((node) => [node.name,node.name])
    ];
    const targets = (name) => server.nodes.filter((node) => pinnedNode ? node === pinnedNode : !name || node.name === name);
    const eligible = (nodes,command) => nodes.filter((node) => server.stoppedNodes.includes(node.name) === (command === 'start'));
    function impact(affected,command) {
      if (command === 'start') return '꺼진 노드에만 데모 전원 켜기를 적용합니다.';
      const names = affected.map((node) => node.name);
      const guests = server.records.filter((vm) => vm.run && !vm.template && names.includes(vm.host));
      return `실행 중인 VM·LXC ${guests.length}개의 서비스가 ${command === 'restart' ? '일시 중단됩니다.' : '중단됩니다.'}`;
    }
    function review(selected,command) {
      const choice = choices.find(([id]) => id === command);
      if (!choice) throw new Error('전원 작업을 선택해 주세요.');
      const affected = eligible(selected,command);
      if (!affected.length) throw new Error('해당 작업을 적용할 노드가 없습니다.');
      reviewPower(command,affected.map((node) => node.name),impact(affected,command),() => {
        if (eligible(affected,command).length !== affected.length) throw new Error('대상 노드의 전원 상태가 변경되었습니다. 대상을 다시 선택해 주세요.');
        const stopped = new Set(server.stoppedNodes);
        for (const node of affected) {
          if (command === 'stop') stopped.add(node.name);
          else {
            stopped.delete(node.name);
            node.uptime = '0분';
          }
          logTask(`${node.name} 물리 서버 ${choice[1]}`,server.name,node.name);
        }
        server.stoppedNodes = [...stopped];
      });
    }
    if (directShutdown) {
      review(targets(''),'stop');
      return;
    }
    const fields = selectField('대상','node',scope)
      + `<fieldset class="host-power-choices"><legend>전원 작업</legend>${choices.map(([id,label,graphic]) => `<label><input type="radio" name="power" value="${id}"><span><i data-lucide="${graphic}" aria-hidden="true"></i>${label}</span></label>`).join('')}</fieldset>`
      + '<div class="host-power-impact" aria-live="polite"></div>';
    openDialog('물리 서버 전원',`${escapeHTML(server.name)} · Proxmox VE · 전원 제어 데모`,fields,
      (values) => review(targets(values.get('node')),values.get('power')),'대상 확인');

    const form = document.getElementById('hsm-dialog-form');
    const controls = form.elements;
    function update() {
      const selected = targets(controls.node.value);
      for (const radio of controls.power) radio.disabled = !eligible(selected,radio.value).length;
      const enabled = [...controls.power].filter((radio) => !radio.disabled);
      if (!enabled.some((radio) => radio.checked)) {
        const preferred = enabled.find((radio) => radio.value === 'start') || enabled.find((radio) => radio.value === 'stop');
        if (!preferred) return;
        preferred.checked = true;
      }
      const command = controls.power.value;
      const affected = eligible(selected,command);
      const names = affected.map((node) => node.name);
      form.querySelector('.host-power-impact').innerHTML = `<strong>${names.map(escapeHTML).join(', ')}</strong><small>${escapeHTML(impact(affected,command))}</small>`;
      form.querySelector('.form-error').hidden = true;
    }
    form.addEventListener('change',(event) => {
      if (['node','power'].includes(event.target.name)) update();
    });
    update();
  }

  function nodeView(server) {
    return section('노드 목록',rows(server.nodes,(node,index) => {
      const online = !server.stoppedNodes.includes(node.name);
      const readings = online ? ` · CPU ${node.cpu}% · RAM ${node.memory}` : '';
      return row(node.name,(node.address || '클러스터 노드')+readings,
        `<span class="actions">${chip(online ? '온라인' : '종료됨',online ? 'up' : 'down')}${online ? entryAction('pve-shell',index,'셸') : ''}${hostPowerButton(server,index)}</span>`,'server');
    }),hostPowerButton(server))
      + group(
        section('시스템 유지보수',row('패키지 업데이트','현재 업데이트 목록을 확인하고 작업을 예약합니다.',action('pve-update','업데이트 확인','refresh-cw','',true))
          + row('시스템 로그','최근 이벤트와 유지보수 작업',action('pve-logs','로그 보기','list',''))),
        section('작업 기록',taskRows(server.tasks.slice(0,4)))
      );
  }

  function clusterView(server, data) {
    return group(
      section('클러스터 멤버',rows(server.nodes,(node) => row(node.name,node.address || '클러스터 멤버',chip(server.stoppedNodes.includes(node.name) ? '오프라인' : '연결됨',server.stoppedNodes.includes(node.name) ? 'down' : 'up'),'server')),
        action('pve-node-add','노드 추가','plus','',true)),
      section('고가용성',rows(data.ha,(item,index) => row(`게스트 ${item.guest}`,`그룹 ${item.group} · ${item.policy}`,entryAction('pve-ha-remove',index,'제거'))),action('pve-ha-add','리소스 등록','plus','',true)),
      section('복제 작업',rows(data.replication,(item,index) => row(`게스트 ${item.guest} → ${item.destination}`,item.schedule,entryAction('pve-replicate',index,'지금 실행'))),action('pve-replication-add','복제 추가','plus','',true)),
      section('Ceph 풀',rows(data.ceph,(item,index) => row(item.name,`복제본 ${item.size}개`,entryAction('pve-ceph-remove',index,'제거'))),action('pve-ceph-add','풀 추가','plus','',true))
    );
  }

  function backupsView(server, data) {
    const schedule = section('백업 일정',rows(data.backups,(item,index) => row(item.name,`${item.schedule} · ${item.storage}`,
      `<span class="actions">${entryAction('pve-backup-run',index,'실행')}${entryAction('pve-backup-toggle',index,item.enabled ? '활성 · 끄기' : '중지 · 켜기')}</span>`,'calendar-clock')),action('pve-backup-add','일정 추가','plus','primary',true));
    const catalog = server.records.flatMap((record) => record.backups.map((backup,index) => ({ record, backup, index })));
    return schedule + section('백업 카탈로그',rows(catalog,(item) => {
      const target = `${item.record.id}:${item.index}`;
      return row(`${item.record.id} · ${item.record.name}`,`${item.backup.name} · ${item.backup.date}`,entryAction('pve-backup-restore',target,'복원'),'archive');
    }));
  }

  function storageView(data) {
    const server = getServer();
    return group(
      section('스토리지',rows(data.storage,(item,index) => row(item.name,`${item.kind} · ${item.content}`,`<span class="actions">${value(item.name === 'nas-backup' ? `${(100-server.backupFree/2048*100).toFixed(1)}% · ${server.backupFree.toFixed(1)} GiB 남음` : item.usage)}${item.name === 'nas-backup' && !server.archivesPruned ? action('free-backups','오래된 백업 정리',null,'',true) : ''}${entryAction('pve-storage-remove',index,'제거')}</span>`,'hard-drive')),action('pve-storage-add','저장소 추가','plus','',true)),
      section('ISO와 템플릿',rows(data.media,(item,index) => row(item.name,`${item.kind} · ${item.storage}`,entryAction('pve-media-remove',index,'제거'),'file-archive')),action('pve-media-add','미디어 등록','plus','',true))
    );
  }

  function networkView(data) {
    return group(
      section('네트워크 인터페이스',rows(data.interfaces,(item) => row(item.name,`${item.kind} · ${item.address}`,chip('연결됨','up'),'network')),action('pve-interface-add','인터페이스 추가','plus','',true)),
      section('SDN · 가상 네트워크',rows(data.networks,(item,index) => row(item.name,`VLAN ${item.vlan} · ${item.zone}`,entryAction('pve-vnet-remove',index,'제거'),'waypoints')),action('pve-vnet-add','VNet 추가','plus','',true)),
      section('방화벽',rows(data.firewall,(item,index) => row(`${item.direction} · ${item.policy}`,`${item.protocol} ${item.port} · ${item.source}`,entryAction('pve-firewall-remove',index,'제거'),'shield-check')),
        `<span class="actions">${action('pve-firewall-toggle',data.firewallEnabled ? '켜짐 · 끄기' : '꺼짐 · 켜기','shield','',true)}${action('pve-firewall-add','규칙 추가','plus','',true)}</span>`)
    );
  }

  function accessView(server, data) {
    return group(
      section('사용자와 그룹',rows(data.users,(item,index) => row(item.name,`${item.group} · ${item.role}`,entryAction('pve-user-remove',index,'제거'),'user-round')),action('pve-user-add','사용자 등록','plus','',true)),
      section('API 토큰',rows(data.tokens,(item,index) => row(item.name,`${item.user} · ${item.role}`,entryAction('pve-token-remove',index,'폐기'),'key-round')),action('pve-token-add','토큰 등록','plus','',true)),
      section('권한',rows(data.permissions,(item,index) => row(item.path,`${item.subject} · ${item.role}`,entryAction('pve-permission-remove',index,'제거'),'shield')),action('pve-permission-add','권한 부여','plus','',true)),
      section('감사 기록',taskRows(server.tasks))
    );
  }

  function renderPage(page) {
    const server = getServer();
    const data = configuration(server);
    if (page === 'pve-shell') {
      const node = server.nodes[state.nodeSelection || 0];
      return header('노드 콘솔',node.name) + terminalView(`${server.id}/${node.name}`,node.name,'노드 셸');
    }
    const body = {
      'pve-nodes': () => nodeView(server),
      'pve-cluster': () => clusterView(server,data),
      'pve-backups': () => backupsView(server,data),
      'pve-storage': () => storageView(data),
      'pve-network': () => networkView(data),
      'pve-access': () => accessView(server,data)
    }[page]();
    return `${header(titles[page])}<div class="workspace-group">${body}</div>`;
  }

  const input = (name,label, options = 'required maxlength="70"') => field(label,name,options);
  const options = (name,label, choices) => selectField(label,name,choices.map((item) => [item,item]));
  const roles = ['PVEAuditor','PVEVMAdmin','PVEDatastoreAdmin','PVEAdmin'];

  function add(data, key, title, fields, names, map = null) {
    openDialog(title,'',fields,(form) => {
      const item = Object.fromEntries(names.map((name) => [name, String(form.get(name)).trim()]));
      if (Object.values(item).some((value) => !value)) throw new Error('필수 항목을 입력해 주세요.');
      if (item.name && data[key].some((entry) => entry.name === item.name)) throw new Error('이미 등록된 이름입니다.');
      data[key].push(map ? map(item) : item);
      logTask(title,item.name || item.guest || item.path || item.port);
    },'등록');
  }

  function remove(data, key, index, title, label) {
    openDialog(title,escapeHTML(label),confirmText('제거'),(form) => {
      checkConfirmation(form,'제거');
      data[key].splice(index,1);
      logTask(title,label);
    },'제거',true);
  }

  function handle(command, entry) {
    const server = getServer();
    const data = configuration(server);
    const index = Number(entry);
    const nodeNames = server.nodes.map((node) => node.name);
    const storageNames = data.storage.map((item) => item.name);
    const guests = server.records.map((record) => String(record.id));
    switch(command) {
      case 'pve-shell':
        state.nodeSelection = index;
        state.page = 'pve-shell';
        render();
        break;
      case 'pve-update':
        openDialog('시스템 업데이트','데모 · 적용할 노드와 유지보수 작업을 확인합니다.',options('node','노드',nodeNames),(form) => logTask('업데이트 예약',form.get('node')),'예약');
        break;
      case 'pve-logs':
        state.page = 'tasks';
        render();
        break;
      case 'pve-node-add':
        add(server,'nodes','노드 추가',input('name','노드 이름')+input('address','주소'),['name','address'],(item) => ({...item,cpu:0,memory:'0 / 32 GB'}));
        break;
      case 'pve-ha-add':
        add(data,'ha','HA 리소스 등록',options('guest','게스트',guests)+options('policy','상태',['started','stopped','ignored'])+input('group','그룹'),['guest','policy','group']);
        break;
      case 'pve-ha-remove':
        remove(data,'ha',index,'HA 리소스 제거',`게스트 ${data.ha[index].guest}`);
        break;
      case 'pve-replication-add':
        add(data,'replication','복제 작업 추가',options('guest','게스트',guests)+options('destination','대상 노드',nodeNames)+input('schedule','일정'),['guest','destination','schedule']);
        break;
      case 'pve-replicate':
        logTask('복제 실행',`게스트 ${data.replication[index].guest} → ${data.replication[index].destination}`);
        render();
        break;
      case 'pve-ceph-add':
        add(data,'ceph','Ceph 풀 추가',input('name','풀 이름')+options('size','복제본',['3','2']),['name','size']);
        break;
      case 'pve-ceph-remove':
        remove(data,'ceph',index,'Ceph 풀 제거',data.ceph[index].name);
        break;
      case 'pve-backup-add':
        add(data,'backups','백업 일정 추가',input('name','이름')+options('storage','저장소',storageNames)+input('schedule','실행 일정'),['name','storage','schedule'],(item) => ({...item,enabled:true}));
        break;
      case 'pve-backup-toggle':
        data.backups[index].enabled = !data.backups[index].enabled;
        logTask('백업 일정 변경',data.backups[index].name);
        render();
        break;
      case 'pve-backup-run':
        openDialog('게스트 백업 실행',escapeHTML(data.backups[index].name),options('guest','게스트',guests),(form)=>{
          const record = server.records.find((entry) => entry.id === form.get('guest'));
          saveGuestBackup(server,record,data.backups[index].name,data.backups[index].storage);
        },'실행');
        break;
      case 'pve-backup-restore': {
        const [id, backupIndex] = entry.split(':');
        const record = server.records.find((item) => item.id === id);
        const archive = record.backups[Number(backupIndex)];
        openDialog('백업 복원',escapeHTML(`${record.name} · ${archive.name}`),confirmText('복원'),(form)=>{
          checkConfirmation(form,'복원');
          logTask(`${record.id} 백업 복원`,archive.name);
        },'복원',true);
        break;
      }
      case 'pve-storage-add':
        add(data,'storage','스토리지 추가',input('name','저장소 ID')+options('kind','유형',['Directory','LVM-thin','ZFS','NFS','Proxmox Backup Server','Ceph RBD'])+options('content','콘텐츠',['VM 디스크','백업','ISO · LXC 템플릿']),['name','kind','content'],(item)=>({...item,usage:'0 GB'}));
        break;
      case 'pve-storage-remove':
        if (data.backups.some((item) => item.storage === data.storage[index].name) || data.media.some((item) => item.storage === data.storage[index].name)) {
          openDialog('스토리지 참조 확인','백업 일정 또는 미디어에서 사용 중입니다.','',()=>{},'확인');
          break;
        }
        remove(data,'storage',index,'스토리지 제거',data.storage[index].name);
        break;
      case 'pve-media-add':
        add(data,'media','미디어 등록',input('name','파일 이름')+options('kind','유형',['ISO','LXC 템플릿'])+options('storage','저장소',storageNames),['name','kind','storage']);
        break;
      case 'pve-media-remove':
        remove(data,'media',index,'미디어 제거',data.media[index].name);
        break;
      case 'pve-interface-add':
        add(data,'interfaces','인터페이스 추가',input('name','이름')+options('kind','유형',['Linux Bridge','Bond','VLAN'])+input('address','주소 / CIDR'),['name','kind','address']);
        break;
      case 'pve-vnet-add':
        add(data,'networks','가상 네트워크 추가',input('name','VNet ID')+input('vlan','VLAN ID','required type="number" min="1" max="4094"')+input('zone','Zone'),['name','vlan','zone']);
        break;
      case 'pve-vnet-remove':
        remove(data,'networks',index,'VNet 제거',data.networks[index].name);
        break;
      case 'pve-firewall-toggle':
        openDialog('방화벽 상태 변경',data.firewallEnabled ? '클러스터 방화벽을 끄도록 설정합니다.' : '클러스터 방화벽을 켜도록 설정합니다.',confirmText('변경'),(form)=>{
          checkConfirmation(form,'변경');
          data.firewallEnabled = !data.firewallEnabled;
          logTask('방화벽 상태 변경',data.firewallEnabled ? '켜짐' : '꺼짐');
        },'변경',true);
        break;
      case 'pve-firewall-add':
        add(data,'firewall','방화벽 규칙 추가',options('direction','방향',['IN','OUT'])+options('protocol','프로토콜',['TCP','UDP'])+input('port','포트','required type="number" min="1" max="65535"')+options('policy','정책',['ACCEPT','DROP','REJECT'])+input('source','대상 CIDR'),['direction','protocol','port','policy','source']);
        break;
      case 'pve-firewall-remove':
        remove(data,'firewall',index,'방화벽 규칙 제거',`${data.firewall[index].protocol} ${data.firewall[index].port}`);
        break;
      case 'pve-user-add':
        add(data,'users','사용자 등록',input('name','사용자 ID')+input('group','그룹')+options('role','역할',roles),['name','group','role']);
        break;
      case 'pve-user-remove':
        remove(data,'users',index,'사용자 제거',data.users[index].name);
        break;
      case 'pve-token-add':
        add(data,'tokens','데모 API 토큰 등록',input('name','토큰 별칭')+options('user','사용자',data.users.map((item)=>item.name))+options('role','범위',roles),['name','user','role']);
        break;
      case 'pve-token-remove':
        remove(data,'tokens',index,'토큰 폐기',data.tokens[index].name);
        break;
      case 'pve-permission-add':
        add(data,'permissions','권한 부여',input('path','리소스 경로')+options('subject','사용자',data.users.map((item)=>item.name))+options('role','역할',roles),['path','subject','role']);
        break;
      case 'pve-permission-remove':
        remove(data,'permissions',index,'권한 제거',data.permissions[index].path);
        break;
    }
  }

  return {
    hasPage: (page) => Object.hasOwn(titles,page) || page === 'pve-shell',
    openHostPower,
    renderPage,
    configuration,
    handle
  };
};
