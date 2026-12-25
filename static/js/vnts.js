/* VNT 服务端管理后台逻辑：token 标签 + 设备列表 + 服务端版本 + token 管理 */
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
        white: {
            enabled: false,
            tokens: [],
            search: '',
            limitEnabled: true,
            limitSystem: 255,
            limitMin: 1,
            limitMax: 255
        }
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
                ['在线设备数上限', v.token_limit ? (v.token_limit.enabled ? ('启用，系统级单 token 上限 ' + v.token_limit.default + '（' + v.token_limit.min + '-' + v.token_limit.max + '）') : '未限制') : '未限制']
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
            var del = el('span', 'group-del', '×');
            del.title = '清理该 token 的活动状态（设备踢下线并释放已分配虚拟 IP）';
            del.onclick = function (ev) {
                if (ev && ev.stopPropagation) {
                    ev.stopPropagation();
                }
                askDeleteToken(g);
            };
            item.appendChild(del);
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

    /* 清理组网 token 的活动状态：弹窗三选一——否(默认)只清活动状态、是同步删白名单、取消不操作 */
    var pendingDeleteToken = null;

    function askDeleteToken(token) {
        pendingDeleteToken = token;
        $('delTokenName').textContent = token;
        $('delTokenAlert').className = 'alert';
        openModal('delTokenModal');
        var btn = $('delTokenNo');
        if (btn && btn.focus) {
            btn.focus();
        }
    }

    function cancelDeleteToken() {
        pendingDeleteToken = null;
        closeModal('delTokenModal');
    }

    function doDeleteToken(syncWhite) {
        var token = pendingDeleteToken;
        if (!token) {
            return;
        }
        $('delTokenAlert').className = 'alert';
        post('api/white_token_delete', { token: token, sync_white: !!syncWhite }).then(function (res) {
            if (!res || res.code !== 200 || !res.data) {
                $('delTokenAlert').textContent = '操作失败：' + ((res && res.message) ? res.message : '未知错误');
                $('delTokenAlert').className = 'alert show';
                return;
            }
            var d = res.data;
            var msg = '已清除 token「' + d.token + '」的活动状态\n'
                + '· 踢下线设备：' + d.kicked + ' / ' + d.devices + ' 台\n'
                + '· 释放已分配虚拟 IP：' + d.devices + ' 个\n'
                + '· 白名单记录：' + (d.sync_white
                    ? (d.removed_record ? '已同步删除并写盘' : '原本不在列表，未改动')
                    : '保留未改动');
            if (d.in_white) {
                msg += '\n该 token 仍在白名单中，设备重新注册不受影响';
                if (d.enabled) {
                    msg += '（白名单已启用，此 token 允许注册）';
                }
            } else {
                msg += '\n该 token 已不在白名单中';
                if (d.enabled) {
                    msg += '，白名单已启用，设备将无法再注册';
                } else {
                    msg += '，但白名单未启用，设备仍可注册';
                }
            }
            window.alert(msg);
            closeModal('delTokenModal');
            pendingDeleteToken = null;
            loadGroups().catch(function () { });
            refreshCounts();
            if (state.current === token) {
                state.current = null;
                state.info = null;
                renderPanel();
            }
        }).catch(function () {
            $('delTokenAlert').textContent = '请求服务端失败';
            $('delTokenAlert').className = 'alert show';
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

    /* ---------------- token 管理（白名单 / 有效期 / 中继） ---------------- */

    function whiteEmpty() {
        return {
            enabled: false,
            tokens: [],
            search: '',
            limitEnabled: true,
            limitSystem: 255,
            limitMin: 1,
            limitMax: 255
        };
    }

    /* 把接口返回的 token 管理设置转成前端状态 */
    function toWhiteState(d) {
        return {
            enabled: !!(d && d.enabled),
            tokens: (d && d.tokens ? d.tokens : []).slice(),
            search: '',
            limitEnabled: !d || d.limit_enabled !== false,
            limitSystem: (d && d.limit_system) || 255,
            limitMin: (d && d.limit_min) || 1,
            limitMax: (d && d.limit_max) || 255
        };
    }

    function openWhiteModal() {
        $('whiteAlert').className = 'alert';
        post('api/white_token', {}).then(function (res) {
            if (res && res.code === 200 && res.data) {
                state.white = toWhiteState(res.data);
            } else {
                state.white = whiteEmpty();
            }
            renderWhite();
            openModal('whiteModal');
        }).catch(function () {
            state.white = whiteEmpty();
            renderWhite();
            openModal('whiteModal');
        });
    }

    function renderWhite() {
        $('whiteEnable').checked = state.white.enabled;
        $('limitEnable').checked = state.white.limitEnabled;
        $('limitSystem').value = state.white.limitSystem;
        var list = $('whiteList');
        list.innerHTML = '';
        var sb = $('whiteSearch');
        if (sb && (state.white.search || '') === '' && sb.value) {
            sb.value = '';
        }
        var kw = (state.white.search || '').trim().toLowerCase();
        var shown = state.white.tokens.filter(function (t) {
            return !kw || String(t.token).toLowerCase().indexOf(kw) > -1;
        });
        var countLine = el('div', 'list-count', kw
            ? ('匹配 ' + shown.length + ' / 共 ' + state.white.tokens.length + ' 条')
            : ('共 ' + state.white.tokens.length + ' 条'));
        list.appendChild(countLine);
        if (!shown.length) {
            list.appendChild(el('span', 'muted', state.white.tokens.length ? '没有匹配的 token' : '列表为空'));
        }
        shown.forEach(function (t) {
            var idx = state.white.tokens.indexOf(t);
            var row = el('div');
            row.style.cssText = 'display:flex;align-items:center;gap:8px;margin:6px 0;flex-wrap:wrap';

            var name = el('span', null, t.token);
            name.style.cssText = 'flex:1;min-width:150px;word-break:break-all';
            row.appendChild(name);

            var days = document.createElement('input');
            days.type = 'number';
            days.min = '0';
            days.max = '65535';
            days.title = '有效期(天)，0 表示永久';
            days.style.width = '86px';
            days.value = t.valid_days || 0;
            days.onchange = function () {
                var v = parseInt(this.value, 10);
                t.valid_days = (!v || v < 0) ? 0 : v;
                this.value = t.valid_days;
            };
            row.appendChild(days);

            // 启用日期与到期日一并显示；到期日为最后可用日，该日 24:00（次日 0 点）前仍有效
            var state1 = el('span', null, '');
            state1.style.cssText = 'min-width:200px;color:#6b7280';
            var parts = [];
            parts.push(t.activate_date ? ('启用 ' + t.activate_date) : '未启用');
            if (t.expired) {
                parts.push('已过期 ' + (t.expire_date || ''));
                state1.style.color = '#dc2626';
                state1.title = '已过到期日（到期日当天 24 点前仍有效）';
            } else if (t.expire_date) {
                parts.push('到期 ' + t.expire_date);
                state1.title = '到期日当天 24:00（次日 0 点）前仍可注册';
            } else {
                parts.push('永久有效');
            }
            state1.textContent = parts.join('，');
            row.appendChild(state1);

            var limitBox = document.createElement('input');
            limitBox.type = 'number';
            limitBox.min = String(state.white.limitMin);
            limitBox.max = String(state.white.limitMax);
            limitBox.style.width = '92px';
            limitBox.title = '该 token 的在线设备数量限制，留空表示 255（可填 1-255）';
            limitBox.placeholder = '255';
            if (t.max_online) {
                limitBox.value = t.max_online;
            }
            limitBox.onchange = function () {
                var v = parseInt(this.value, 10);
                if (!v || v < state.white.limitMin || v > state.white.limitMax) {
                    t.max_online = null;
                    this.value = '';
                    return;
                }
                t.max_online = v;
                this.value = v;
            };
            row.appendChild(limitBox);

            var relayWrap = document.createElement('label');
            relayWrap.style.cssText = 'display:flex;align-items:center;gap:4px;cursor:pointer';
            var relayBox = document.createElement('input');
            relayBox.type = 'checkbox';
            relayBox.checked = !!t.relay;
            relayBox.onchange = function () {
                t.relay = this.checked;
            };
            relayWrap.appendChild(relayBox);
            relayWrap.appendChild(document.createTextNode('中继'));
            row.appendChild(relayWrap);

            var x = el('button', 'chip-x', '×');
            x.title = '从列表移除';
            x.onclick = function () {
                if (!window.confirm('确定从白名单中移除该 token？\ntoken：' + t.token +
                    '\n\n移除后需点击“保存”才会写入服务端生效。')) {
                    return;
                }
                state.white.tokens.splice(idx, 1);
                renderWhite();
            };
            row.appendChild(x);
            list.appendChild(row);
        });

        var groups = $('whiteGroups');
        groups.innerHTML = '';
        if (!state.groups.length) {
            groups.appendChild(el('span', 'muted', '暂无组网 token'));
        }
        state.groups.forEach(function (t) {
            var inList = state.white.tokens.some(function (v) {
                return v.token === t;
            });
            var chip = el('button', 'chip' + (inList ? ' on' : ''), t);
            chip.title = inList ? '已在列表中' : '点击加入列表';
            if (inList) {
                chip.disabled = true;
            } else {
                chip.onclick = function () {
                    state.white.tokens.push({ token: t, valid_days: 0, relay: true, max_online: null });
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
        if (!state.white.tokens.some(function (x) { return x.token === v; })) {
            state.white.tokens.push({ token: v, valid_days: 0, relay: true, max_online: null });
        }
        $('whiteInput').value = '';
        renderWhite();
    }

    function saveWhite() {
        $('whiteAlert').className = 'alert';
        state.white.enabled = $('whiteEnable').checked;
        state.white.limitEnabled = $('limitEnable').checked;
        var sys = parseInt($('limitSystem').value, 10);
        if (!sys || sys < state.white.limitMin || sys > state.white.limitMax) {
            $('whiteAlert').textContent = '系统级单 token 设备上限需要填写 ' + state.white.limitMin + '-' +
                state.white.limitMax + ' 之间的整数';
            $('whiteAlert').className = 'alert show';
            return;
        }
        state.white.limitSystem = sys;
        // 两级上限互不影响：这里只校验每条自己的取值范围，不跨级比较
        var records = [];
        for (var i = 0; i < state.white.tokens.length; i++) {
            var t = state.white.tokens[i];
            if (t.max_online && (t.max_online < state.white.limitMin || t.max_online > state.white.limitMax)) {
                $('whiteAlert').textContent = 'token「' + t.token + '」的设备数量限制需要填写 ' +
                    state.white.limitMin + '-' + state.white.limitMax + ' 之间的整数';
                $('whiteAlert').className = 'alert show';
                return;
            }
            records.push({
                token: t.token,
                valid_days: t.valid_days || 0,
                relay: !!t.relay,
                max_online: t.max_online || null
            });
        }
        post('api/white_token_save', {
            enabled: state.white.enabled,
            tokens: records,
            limit_enabled: state.white.limitEnabled,
            limit_system: sys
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

    function nameFormat(name) {
        name = (name || '').toLowerCase();
        if (name.indexOf('.csv') > -1) {
            return 'csv';
        }
        if (name.indexOf('.yaml') > -1 || name.indexOf('.yml') > -1) {
            return 'yaml';
        }
        return '';
    }

    function downloadText(filename, text) {
        var blob = new Blob([text], { type: 'text/yaml;charset=utf-8' });
        var url = URL.createObjectURL(blob);
        var a = document.createElement('a');
        a.href = url;
        a.download = filename || 'white_tokens.yaml';
        document.body.appendChild(a);
        a.click();
        document.body.removeChild(a);
        setTimeout(function () {
            URL.revokeObjectURL(url);
        }, 2000);
    }

    /* 导出备份：拿到整份 white_tokens.yaml，存到本机或带到另一台服务端 */
    function exportWhite() {
        $('whiteAlert').className = 'alert';
        post('api/white_token_export', {}).then(function (res) {
            if (res && res.code === 200 && res.data) {
                var d = res.data;
                downloadText(d.filename || 'white_tokens.yaml', d.content || '');
                $('whiteAlert').textContent = '已导出 ' + (d.total || 0) +
                    ' 条 token 的备份文件（含有效期、启用日期与中继开关）';
                $('whiteAlert').className = 'alert show';
            } else {
                $('whiteAlert').textContent = '导出失败：' + ((res && res.message) ? res.message : '未知错误');
                $('whiteAlert').className = 'alert show';
            }
        }).catch(function () {
            $('whiteAlert').textContent = '请求服务端失败';
            $('whiteAlert').className = 'alert show';
        });
    }

    /* 从备份恢复：整体覆盖 token 列表，白名单开关保持不变 */
    function restoreWhite() {
        $('whiteAlert').className = 'alert';
        var input = $('whiteRestoreFile');
        if (!input.files || !input.files.length) {
            $('whiteAlert').textContent = '请先选择备份文件';
            $('whiteAlert').className = 'alert show';
            return;
        }
        var file = input.files[0];
        var format = nameFormat(file.name);
        if (!window.confirm('恢复将用备份文件里的 token 整体覆盖现有列表\n' +
            '（白名单开关保持不变，只恢复列表）。\n\n文件：' + file.name + '\n\n确定继续？')) {
            return;
        }
        var reader = new FileReader();
        reader.onload = function () {
            post('api/white_token_restore', {
                content: String(reader.result || ''),
                format: format
            }).then(function (res) {
                if (res && res.code === 200 && res.data) {
                    var d = res.data;
                    state.white = toWhiteState(d.tokens);
                    renderWhite();
                    input.value = '';
                    $('whiteAlert').textContent = '恢复完成：当前共 ' + d.total + ' 条（新增 ' + d.imported +
                        '，覆盖 ' + d.updated + '，跳过 ' + d.skipped + '）；白名单开关未改动';
                    $('whiteAlert').className = 'alert show';
                } else {
                    $('whiteAlert').textContent = '恢复失败：' + ((res && res.message) ? res.message : '未知错误');
                    $('whiteAlert').className = 'alert show';
                }
            }).catch(function () {
                $('whiteAlert').textContent = '请求服务端失败';
                $('whiteAlert').className = 'alert show';
            });
        };
        reader.onerror = function () {
            $('whiteAlert').textContent = '读取文件失败';
            $('whiteAlert').className = 'alert show';
        };
        reader.readAsText(file);
    }

    /* 批量导入：只追加新 token，不修改已有 token；出现已存在的 token 时整份拒绝 */
    function importWhite() {
        $('whiteAlert').className = 'alert';
        var input = $('whiteFile');
        if (!input.files || !input.files.length) {
            $('whiteAlert').textContent = '请先选择 YAML 或 CSV 文件';
            $('whiteAlert').className = 'alert show';
            return;
        }
        var file = input.files[0];
        var format = nameFormat(file.name);
        var reader = new FileReader();
        reader.onload = function () {
            post('api/white_token_import', {
                content: String(reader.result || ''),
                format: format
            }).then(function (res) {
                if (res && res.code === 200 && res.data) {
                    var d = res.data;
                    state.white = toWhiteState(d.tokens);
                    renderWhite();
                    input.value = '';
                    $('whiteAlert').textContent = '导入完成：新增 ' + d.imported + ' 条，跳过 ' +
                        d.skipped + ' 条，当前共 ' + d.total + ' 条（已有 token 未改动）';
                    $('whiteAlert').className = 'alert show';
                } else {
                    $('whiteAlert').textContent = '导入失败：' + ((res && res.message) ? res.message : '未知错误');
                    $('whiteAlert').className = 'alert show';
                }
            }).catch(function () {
                $('whiteAlert').textContent = '请求服务端失败';
                $('whiteAlert').className = 'alert show';
            });
        };
        reader.onerror = function () {
            $('whiteAlert').textContent = '读取文件失败';
            $('whiteAlert').className = 'alert show';
        };
        reader.readAsText(file);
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
        $('delTokenNo').onclick = function () { doDeleteToken(false); };
        $('delTokenYes').onclick = function () { doDeleteToken(true); };
        $('delTokenCancel').onclick = cancelDeleteToken;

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
        // 改系统级单 token 上限：只校验自身范围，不再联动修改各 token 自己的设置
        $('limitSystem').onchange = function () {
            var sys = parseInt(this.value, 10);
            if (!sys || sys < state.white.limitMin || sys > state.white.limitMax) {
                this.value = state.white.limitSystem;
                return;
            }
            state.white.limitSystem = sys;
            renderWhite();
        };
        $('whiteAdd').onclick = addWhite;
        $('whiteSearch').oninput = function () {
            state.white.search = this.value;
            renderWhite();
        };
        $('whiteSave').onclick = saveWhite;
        $('whiteImport').onclick = importWhite;
        $('whiteExport').onclick = exportWhite;
        $('whiteRestore').onclick = restoreWhite;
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
