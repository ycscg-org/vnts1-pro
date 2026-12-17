/* VNT 服务端管理后台逻辑：token 标签 + 设备列表 + 服务端版本 + 订阅生成 */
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
        filter: ''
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
                ['token 白名单', v.white_token && v.white_token.length ? v.white_token.join('、') : '未限制']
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
            td.colSpan = 10;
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

            [ipTd, nameTd, idTd, verTd, statusTd, addrTd, encTd, statTd, timeTd, actTd].forEach(function (td) {
                tr.appendChild(td);
            });
            tbody.appendChild(tr);
        });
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

    /* ---------------- 订阅配置生成 ---------------- */

    function lines(id) {
        var v = $(id).value || '';
        return v.split('\n').map(function (s) {
            return s.trim();
        }).filter(function (s) {
            return s.length > 0;
        });
    }

    function one(id) {
        var v = ($(id).value || '').trim();
        return v.length ? v : null;
    }

    function num(id) {
        var v = one(id);
        if (v === null) {
            return null;
        }
        var n = parseInt(v, 10);
        return isNaN(n) ? null : n;
    }

    function openSubModal() {
        $('subAlert').className = 'alert';
        $('subResult').className = 'result-block';
        if (state.current) {
            $('subToken').value = state.current;
        }
        openModal('subModal');
    }

    function genSubscription() {
        var token = ($('subToken').value || '').trim();
        $('subAlert').className = 'alert';
        if (!token) {
            $('subAlert').textContent = '组网 token 不能为空';
            $('subAlert').className = 'alert show';
            return;
        }
        var body = {
            token: token,
            device_id: one('subDeviceId'),
            name: one('subName'),
            server_address: lines('subServer'),
            stun_server: lines('subStun'),
            dns: lines('subDns'),
            in_ips: lines('subIn'),
            out_ips: lines('subOut'),
            auto_subnet: $('subAutoSubnet').checked,
            password: one('subPassword'),
            mtu: num('subMtu'),
            ip: one('subIp'),
            use_channel: one('subChannel'),
            punch_model: one('subPunch'),
            cipher_model: one('subCipher')
        };
        if ($('subTcp').checked) {
            body.tcp = true;
        }
        if ($('subServerEncrypt').checked) {
            body.server_encrypt = true;
        }
        if ($('subFinger').checked) {
            body.finger = true;
        }
        post('api/subscription', body).then(function (res) {
            if (res && res.code === 200 && res.data) {
                $('subUrl').value = res.data.url;
                $('subConfig').value = res.data.config;
                $('subResult').className = 'result-block show';
            } else {
                $('subAlert').textContent = '生成失败：' + ((res && res.message) ? res.message : '未知错误');
                $('subAlert').className = 'alert show';
            }
        }).catch(function () {
            $('subAlert').textContent = '请求服务端失败';
            $('subAlert').className = 'alert show';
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
        $('btnSub').onclick = openSubModal;
        $('btnLogout').onclick = requireLogin;
        $('autoRefresh').onchange = function () {
            state.auto = this.checked;
        };
        $('subConfirm').onclick = genSubscription;
        $('subCopy').onclick = function () {
            copyText($('subUrl').value, this);
        };
        $('cfgCopy').onclick = function () {
            copyText($('subConfig').value, this);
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
