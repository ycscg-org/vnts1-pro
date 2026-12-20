/* VNT 服务端管理后台逻辑：token 标签 + 设备列表 + 服务端版本 + token 白名单 */
(function () {
    'use strict';

    var state = {
        version: null,
        groups: [],
        counts: {},
        current: null,
        info: null,
        auto: true,
        timer: null,
        filter: '',
        white: { enabled: false, tokens: [] },
        limit: { enabled: true, default: 100, min: 1, max: 255, tokens: {} }
    };

    function $(id) {
        return document.getElementById(id);
    }

    function auth() {
        var name = 'auth=';
        var parts = document.cookie.split(';');
        for (var i = 0; i < parts.length; i++) {
            var c = parts[i].trim();
            if (c.indexOf(name) === 0) {
                return c.substring(name.length);
            }
        }
        return '';
    }

    function requireLogin() {
        document.cookie = 'auth=; expires=Thu, 01 Jan 1970 00:00:00 GMT';
        window.location.replace('login.html');
    }

    function post(path, body) {
        return fetch(path, {
            method: 'POST',
            headers: {
                'Content-Type': 'application/json',
                'Authorization': 'Bearer ' + auth()
            },
            body: JSON.stringify(body || {})
        }).then(function (res) {
            return res.json();
        }).then(function (data) {
            if (data && data.code === 401) {
                requireLogin();
                throw new Error('未登录');
            }
            return data;
        });
    }

    function el(tag, cls, text) {
        var node = document.createElement(tag);
        if (cls) {
            node.className = cls;
        }
        if (text !== undefined && text !== null) {
            node.textContent = text;
        }
        return node;
    }

    function fmtBytes(n) {
        if (n === undefined || n === null) {
            return '-';
        }
        var units = ['B', 'KB', 'MB', 'GB', 'TB'];
        var i = 0;
        var v = Number(n);
        while (v >= 1024 && i < units.length - 1) {
            v = v / 1024;
            i++;
        }
        return (i === 0 ? v : v.toFixed(v >= 100 ? 0 : 1)) + ' ' + units[i];
    }

    function fmtTime(s) {
        return s ? s : '-';
    }

    /* ---------------- 服务端版本信息 ---------------- */

    function loadVersion() {
        return post('api/version', {}).then(function (res) {
            if (!res || res.code !== 200 || !res.data) {
                return;
            }
            state.version = res.data;
            $('verText').textContent = '服务端 v' + res.data.version;
            $('verSerial').textContent = '序列号 ' + res.data.serial_number;
            $('verPort').textContent = '数据端口 ' + res.data.port + ' / Web ' + res.data.web_port;
        }).catch(function () { });
    }

    function showSysInfo() {
        var v = state.version;
        var body = $('sysBody');
        body.innerHTML = '';
        if (!v) {
            body.appendChild(el('p', 'muted', '版本信息获取失败'));
        } else {
            var rows = [
                ['服务端版本', 'v' + v.version],
                ['构建序列号', v.serial_number],
                ['组网数据端口', v.port + ' (TCP/UDP/WS)'],
                ['Web 后台端口', String(v.web_port)],
                ['虚拟网关', v.gateway],
                ['子网掩码', v.netmask],
                ['广播地址', v.broadcast],
                ['指纹校验', v.check_finger ? '已开启' : '未开启'],
                ['token 白名单', v.white_token && v.white_token.length ? v.white_token.join('、') : '未限制'],
                ['在线设备数上限', v.token_limit ? (v.token_limit.enabled ? ('启用，默认 ' + v.token_limit.default + '（' + v.token_limit.min + '-' + v.token_limit.max + '）') : '未限制') : '未限制']
            ];
            var table = el('table');
            var tbody = el('tbody');
            rows.forEach(function (r) {
                var tr = el('tr');
                tr.appendChild(el('th', null, r[0])).style.textAlign = 'left';
                tr.appendChild(el('td', null, r[1]));
                tbody.appendChild(tr);
            });
            table.appendChild(tbody);
            body.appendChild(table);
        }
        openModal('sysModal');
    }

    /* ---------------- 组网 token 列表 ---------------- */

    function loadGroups() {
        return post('api/group_list', {}).then(function (res) {
            if (!res || res.code !== 200 || !res.data) {
                return;
            }
            var list = res.data.group_list || [];
            var changed = list.length !== state.groups.length || list.some(function (g, i) {
                return state.groups[i] !== g;
            });
            state.groups = list;
            if (changed) {
                refreshCounts();
            }
            renderGroups();
            if (state.current && list.indexOf(state.current) < 0) {
                state.current = null;
                state.info = null;
                renderPanel();
            }
        });
    }

    function refreshCounts() {
        /* 每个组网额外查一次设备数：仅整体刷新时做一次，避免定时轮询放大请求量 */
        state.groups.slice(0, 30).forEach(function (g) {
            post('api/group_info', { group: g }).then(function (res) {
                if (res && res.code === 200 && res.data) {
                    var clients = res.data.clients || [];
                    var online = clients.filter(function (c) {
                        return c.online;
                    }).length;
                    state.counts[g] = { online: online, total: clients.length };
                    renderGroups();
                }
            }).catch(function () { });
        });
    }

    function renderGroups() {
        var box = $('groupList');
        box.innerHTML = '';
        var kw = state.filter.trim();
        var shown = state.groups.filter(function (g) {
            return !kw || g.indexOf(kw) > -1;
        });
        if (!shown.length) {
            box.appendChild(el('div', 'muted', state.groups.length ? '没有匹配的组网 token' : '暂无组网 token（还没有客户端注册）'));
            return;
        }
        shown.forEach(function (g) {
            var item = el('button', 'group-item' + (g === state.current ? ' active' : ''));
            item.appendChild(el('span', 'gname', g));
            var c = state.counts[g];
            var count = el('span', 'gcount');
            if (c) {
                var on = el('span', 'on', String(c.online));
                count.appendChild(on);
                count.appendChild(document.createTextNode(' / ' + c.total));
            } else {
                count.textContent = '-';
            }
            item.appendChild(count);
            item.onclick = function () {
                selectGroup(g);
            };
            box.appendChild(item);
        });
        $('groupCount').textContent = '(' + state.groups.length + ')';
    }

    function selectGroup(group) {
        if (state.current === group && state.info) {
            return;
        }
        state.current = group;
        renderGroups();
        loadGroupInfo().catch(function () { });
    }

    function loadGroupInfo() {
        if (!state.current) {
            return Promise.resolve();
        }
        var group = state.current;
        return post('api/group_info', { group: group }).then(function (res) {
            if (group !== state.current) {
                return;
            }
            if (res && res.code === 200 && res.data) {
                state.info = res.data;
                var clients = res.data.clients || [];
                state.counts[group] = {
                    online: clients.filter(function (c) {
                        return c.online;
                    }).length,
                    total: clients.length
                };
            } else {
                state.info = null;
            }
            renderGroups();
            renderPanel();
        });
    }

    /* ---------------- 主体面板 ---------------- */

    function renderPanel() {
        if (!state.current) {
            $('emptyTip').style.display = 'block';
            $('groupPanel').style.display = 'none';
            return;
        }
        $('emptyTip').style.display = 'none';
        $('groupPanel').style.display = 'block';
        $('groupTitle').textContent = state.current;
        renderCards();
        renderDevices();
    }

    function renderCards() {
        var info = state.info;
        var box = $('netCards');
        box.innerHTML = '';
        if (!info) {
            box.appendChild(el('div', 'muted', '正在读取组网信息…'));
            return;
        }
        var clients = info.clients || [];
        var online = clients.filter(function (c) {
            return c.online;
        }).length;
        var cards = [
            ['虚拟网关', info.gateway_ip],
            ['网段', info.network_ip + ' / ' + info.mask_ip],
            ['在线设备', online + ' / ' + clients.length],
            ['服务端公钥', info.vnts_public_key]
        ];
        cards.forEach(function (c) {
            var card = el('div', 'card');
            card.appendChild(el('div', 'k', c[0]));
            card.appendChild(el('div', 'v mono', c[1]));
            box.appendChild(card);
        });
    }

    function renderDevices() {
        var tbody = $('deviceBody');
        tbody.innerHTML = '';
        var info = state.info;
        if (!info) {
            return;
        }
        var clients = info.clients || [];
        if (!clients.length) {
            var tr = el('tr');
            var td = el('td', 'muted', '该组网下暂无设备记录。若客户端已在运行却看不到记录，说明客户端尚未在服务端完成注册。');
            td.colSpan = 11;
            tr.appendChild(td);
            tbody.appendChild(tr);
            return;
        }
        clients.forEach(function (d) {
            var tr = el('tr');

            var ipTd = el('td', 'mono', d.virtual_ip);

            var nameTd = el('td', null, d.name || '-');

            var idTd = el('td', 'mono', d.device_id || '-');
            idTd.title = d.device_id || '';

            var verTd = el('td', null, d.version || '-');

            var statusTd = el('td');
            statusTd.appendChild(el('span', 'dot' + (d.online ? ' on' : '')));
            statusTd.appendChild(document.createTextNode(d.online ? '在线' : '离线'));

            var addrTd = el('td', 'mono', d.address || '-');

            var encTd = el('td');
            var tags = [];
            if (d.client_secret) {
                tags.push('客户端间加密');
            }
            if (d.server_secret) {
                tags.push('服务端加密');
            }
            encTd.textContent = tags.length ? tags.join('、') : '明文';

            var statTd = el('td');
            var si = d.status_info;
            if (si) {
                var natType = si.is_cone ? '锥形' : '对称';
                statTd.textContent = '↑' + fmtBytes(si.up_stream) + ' ↓' + fmtBytes(si.down_stream) + ' · ' + natType + ' · 直连' + (si.p2p_list ? si.p2p_list.length : 0);
                statTd.title = '状态更新时间：' + fmtTime(si.update_time);
            } else {
                statTd.textContent = '-';
                statTd.className = 'muted';
            }

            var subTd = el('td');
            var subs = d.out_ips || [];
            if (!subs.length) {
                subTd.textContent = '-';
                subTd.className = 'muted';
            } else {
                subs.forEach(function (sub) {
                    var chip = el('button', 'mini-btn' + (sub.enabled ? ' blue' : ''), sub.cidr);
                    chip.style.marginRight = '4px';
                    chip.title = (sub.enabled ? '已下发给其它设备，点击停用' : '已停用，点击启用') +
                        (sub.manual ? '（人工设置）' : '（自动判定）');
                    if (d.stale) {
                        chip.title += '；该设备已长期离线，网段不再下发';
                    }
                    chip.onclick = function () {
                        switchSubnet(d, sub, false);
                    };
                    subTd.appendChild(chip);
                });
            }

            var timeTd = el('td', 'mono', fmtTime(d.last_join_time));

            var actTd = el('td');
            var actions = el('div', 'cell-actions');
            if (d.wg_config) {
                var wgBtn = el('button', 'mini-btn blue', '接入');
                wgBtn.title = '显示 WireGuard 配置';
                wgBtn.onclick = function () {
                    showWgConfig(d);
                };
                actions.appendChild(wgBtn);
            }
            var delBtn = el('button', 'mini-btn danger', '删除');
            delBtn.onclick = function () {
                removeDevice(d);
            };
            actions.appendChild(delBtn);
            actTd.appendChild(actions);

            [ipTd, nameTd, idTd, verTd, statusTd, addrTd, encTd, statTd, subTd, timeTd, actTd].forEach(function (td) {
                tr.appendChild(td);
            });
            tbody.appendChild(tr);
        });
    }

    function switchSubnet(d, sub, force) {
        post('api/subnet_switch', {
            group: state.current,
            virtual_ip: d.virtual_ip,
            network: sub.network,
            prefix: sub.prefix,
            enabled: !sub.enabled,
            force: !!force
        }).then(function (res) {
            if (res && res.code === 200) {
                return loadGroupInfo();
            }
            var msg = res && res.message ? String(res.message)
                : (res && res.data ? String(res.data) : '操作失败');
            if (!force && msg.indexOf('正在被设备') > -1) {
                if (window.confirm(msg + '\n\n确认继续？确认后该网段将从原设备移出。')) {
                    switchSubnet(d, sub, true);
                }
                return;
            }
            window.alert(msg);
        }).catch(function () { });
    }

    function removeDevice(d) {
        if (!window.confirm('确定删除设备？\n虚拟IP：' + d.virtual_ip + '\n设备ID：' + (d.device_id || '-'))) {
            return;
        }
        post('api/remove_client', { group_id: state.current, virtual_ip: d.virtual_ip }).then(function () {
            return loadGroupInfo();
        }).then(function () {
            refreshCounts();
        });
    }

    /* ---------------- WireGuard 接入配置 ---------------- */

    function buildWgConfig(d, info) {
        var wg = d.wg_config;
        var text = '[Interface]\nPrivateKey = ' + wg.secret_key + '\nAddress = ' + wg.ip + '/' + wg.prefix +
            '\n\n[Peer]\nPublicKey = ' + info.vnts_public_key + '\nAllowedIPs = ' + wg.vnts_allowed_ips +
            '\nEndpoint = ' + wg.vnts_endpoint + '\nPersistentKeepalive = ' + wg.persistent_keepalive;
        return text;
    }

    function showWgConfig(d) {
        var text = buildWgConfig(d, state.info || {});
        $('wgMeta').textContent = '设备：' + (d.name || '-') + '（' + d.virtual_ip + '）';
        $('wgText').value = text;
        var qr = $('wgQr');
        qr.innerHTML = '';
        if (typeof QRCode === 'function') {
            new QRCode(qr, { correctLevel: 3, text: text, width: 220, height: 220 });
        }
        openModal('wgModal');
    }

    /* ---------------- token 白名单 ---------------- */

    function openWhiteModal() {
        $('whiteAlert').className = 'alert';
        post('api/white_token', {}).then(function (res) {
            if (res && res.code === 200 && res.data) {
                state.white = {
                    enabled: !!res.data.enabled,
                    tokens: (res.data.tokens || []).slice()
                };
            } else {
                state.white = { enabled: false, tokens: [] };
            }
            renderWhite();
            openModal('whiteModal');
        }).catch(function () {
            state.white = { enabled: false, tokens: [] };
            renderWhite();
            openModal('whiteModal');
        });
    }

    function renderWhite() {
        $('whiteEnable').checked = state.white.enabled;

        var list = $('whiteList');
        list.innerHTML = '';
        if (!state.white.tokens.length) {
            list.appendChild(el('span', 'muted', '白名单为空'));
        }
        state.white.tokens.forEach(function (t) {
            var chip = el('span', 'chip blue', t);
            var x = el('button', 'chip-x', '×');
            x.title = '从白名单移除';
            x.onclick = function () {
                state.white.tokens = state.white.tokens.filter(function (v) {
                    return v !== t;
                });
                renderWhite();
            };
            chip.appendChild(x);
            list.appendChild(chip);
        });

        var groups = $('whiteGroups');
        groups.innerHTML = '';
        if (!state.groups.length) {
            groups.appendChild(el('span', 'muted', '暂无组网 token'));
        }
        state.groups.forEach(function (t) {
            var inList = state.white.tokens.indexOf(t) > -1;
            var chip = el('button', 'chip' + (inList ? ' on' : ''), t);
            chip.title = inList ? '已在白名单中' : '点击加入白名单';
            if (inList) {
                chip.disabled = true;
            } else {
                chip.onclick = function () {
                    state.white.tokens.push(t);
                    renderWhite();
                };
            }
            groups.appendChild(chip);
        });
    }

    function addWhite() {
        var v = ($('whiteInput').value || '').trim();
        if (!v) {
            return;
        }
        if (state.white.tokens.indexOf(v) === -1) {
            state.white.tokens.push(v);
        }
        $('whiteInput').value = '';
        renderWhite();
    }

    function saveWhite() {
        $('whiteAlert').className = 'alert';
        state.white.enabled = $('whiteEnable').checked;
        post('api/white_token_save', {
            enabled: state.white.enabled,
            tokens: state.white.tokens
        }).then(function (res) {
            if (res && res.code === 200) {
                closeModal('whiteModal');
            } else {
                $('whiteAlert').textContent = '保存失败：' + ((res && res.message) ? res.message : '未知错误');
                $('whiteAlert').className = 'alert show';
            }
        }).catch(function () {
            $('whiteAlert').textContent = '请求服务端失败';
            $('whiteAlert').className = 'alert show';
        });
    }

    /* ---------------- token 在线设备数上限 ---------------- */

    function openLimitModal() {
        $('limitAlert').className = 'alert';
        post('api/token_limit', {}).then(function (res) {
            if (res && res.code === 200 && res.data) {
                state.limit = {
                    enabled: !!res.data.enabled,
                    default: res.data.default || 100,
                    min: res.data.min || 1,
                    max: res.data.max || 255,
                    tokens: res.data.tokens || {}
                };
            } else {
                state.limit = { enabled: true, default: 100, min: 1, max: 255, tokens: {} };
            }
            renderLimit();
            openModal('limitModal');
        }).catch(function () {
            state.limit = { enabled: true, default: 100, min: 1, max: 255, tokens: {} };
            renderLimit();
            openModal('limitModal');
        });
    }

    function renderLimit() {
        $('limitEnable').checked = state.limit.enabled;
        $('limitDefault').value = state.limit.default;

        var box = $('limitTokens');
        box.innerHTML = '';
        if (!state.groups.length) {
            box.appendChild(el('span', 'muted', '暂无组网 token'));
            return;
        }
        state.groups.forEach(function (t) {
            var row = el('div');
            row.style.cssText = 'display:flex;align-items:center;gap:8px;margin:6px 0';
            var name = el('span', null, t);
            name.style.cssText = 'flex:1;word-break:break-all';
            row.appendChild(name);

            var input = document.createElement('input');
            input.type = 'number';
            input.style.width = '90px';
            input.min = String(state.limit.min);
            input.max = String(state.limit.max);
            input.placeholder = '默认';
            if (state.limit.tokens[t]) {
                input.value = state.limit.tokens[t];
            }
            input.onchange = function () {
                var v = parseInt(this.value, 10);
                if (!v || v < state.limit.min || v > state.limit.max) {
                    delete state.limit.tokens[t];
                    this.value = '';
                } else {
                    state.limit.tokens[t] = v;
                }
            };
            row.appendChild(input);
            box.appendChild(row);
        });
    }

    function saveLimit() {
        $('limitAlert').className = 'alert';
        state.limit.enabled = $('limitEnable').checked;
        var def = parseInt($('limitDefault').value, 10);
        if (!def || def < state.limit.min || def > state.limit.max) {
            $('limitAlert').textContent = '默认上限需要填写 ' + state.limit.min + '-' + state.limit.max + ' 之间的整数';
            $('limitAlert').className = 'alert show';
            return;
        }
        state.limit.default = def;
        post('api/token_limit_save', {
            enabled: state.limit.enabled,
            default: state.limit.default,
            tokens: state.limit.tokens
        }).then(function (res) {
            if (res && res.code === 200) {
                closeModal('limitModal');
            } else {
                $('limitAlert').textContent = '保存失败：' + ((res && res.message) ? res.message : '未知错误');
                $('limitAlert').className = 'alert show';
            }
        }).catch(function () {
            $('limitAlert').textContent = '请求服务端失败';
            $('limitAlert').className = 'alert show';
        });
    }

    /* ---------------- 通用工具 ---------------- */

    function copyText(text, btn) {
        var ta = document.createElement('textarea');
        ta.value = text;
        ta.style.position = 'fixed';
        ta.style.opacity = '0';
        document.body.appendChild(ta);
        ta.select();
        var ok = false;
        try {
            ok = document.execCommand('copy');
        } catch (e) {
            ok = false;
        }
        document.body.removeChild(ta);
        if (!ok && navigator.clipboard) {
            navigator.clipboard.writeText(text);
            ok = true;
        }
        if (btn) {
            var old = btn.textContent;
            btn.textContent = ok ? '已复制' : '复制失败';
            setTimeout(function () {
                btn.textContent = old;
            }, 1500);
        }
    }

    function openModal(id) {
        $(id).classList.add('show');
    }

    function closeModal(id) {
        $(id).classList.remove('show');
    }

    function bindModalClose() {
        Array.prototype.forEach.call(document.querySelectorAll('[data-close]'), function (node) {
            node.onclick = function () {
                closeModal(node.getAttribute('data-close'));
            };
        });
        Array.prototype.forEach.call(document.querySelectorAll('.modal'), function (m) {
            m.onclick = function (e) {
                if (e.target === m) {
                    closeModal(m.id);
                }
            };
        });
    }

    function refreshAll() {
        loadVersion();
        loadGroups().then(function () {
            if (state.current) {
                return loadGroupInfo();
            }
        }).catch(function () { });
    }

    function init() {
        if (!auth()) {
            window.location.replace('login.html');
            return;
        }
        bindModalClose();

        $('filterInput').oninput = function () {
            state.filter = this.value;
            renderGroups();
        };
        $('btnRefresh').onclick = function () {
            refreshAll();
        };
        $('btnSys').onclick = showSysInfo;
        $('btnWhite').onclick = openWhiteModal;
        $('btnLogout').onclick = requireLogin;
        $('autoRefresh').onchange = function () {
            state.auto = this.checked;
        };
        $('btnLimit').onclick = openLimitModal;
        $('limitSave').onclick = saveLimit;
        $('whiteAdd').onclick = addWhite;
        $('whiteSave').onclick = saveWhite;
        $('whiteInput').onkeydown = function (e) {
            if (e.key === 'Enter' || e.keyCode === 13) {
                addWhite();
            }
        };
        $('wgCopy').onclick = function () {
            copyText($('wgText').value, this);
        };
        $('tokenCopy').onclick = function () {
            copyText(state.current || '', this);
        };

        refreshAll();
        state.timer = setInterval(function () {
            if (!state.auto) {
                return;
            }
            loadGroups().then(function () {
                if (state.current) {
                    return loadGroupInfo();
                }
            }).catch(function () { });
        }, 5000);
    }

    if (document.readyState === 'loading') {
        document.addEventListener('DOMContentLoaded', init);
    } else {
        init();
    }
})();
