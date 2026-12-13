// DeskAura 前端 功能格子内容渲染（剪贴板 / 待办 / 随记 / 天气）
// 由 index.html 的内联脚本按原顺序拆出；各段共享同一个全局作用域，必须按 index.html 里的顺序加载。
// 行内容保持原样（含两格缩进），因为跨行模板字符串对空白敏感。

  declareModule('widgets', ['state', 'layout']);

  // ================= 功能格子内容渲染器 =================
  function renderWidgetContent(box, el, body, badgeEl) {
    body.classList.add('widget-body');
    const wtype = box.widgetType;

    // 防止输入框点击冒泡触发窗口失焦/拖拽
    const bindInputFocus = (inp) => {
      inp.addEventListener('mousedown', (e) => {
        e.stopPropagation();
        if (invoke) invoke('focus_window');
      });
    };

    if (wtype === 'clipboard') {
      badgeEl.textContent = `${clipboardHistory.length}`;
      const topRow = document.createElement('div');
      topRow.className = 'w-input-row';
      topRow.innerHTML = `
        <input class="w-input" placeholder="搜索剪贴板历史..." />
        <button class="w-btn subtle" title="清空未置顶记录">清空</button>
      `;
      const filterInp = topRow.querySelector('input');
      const clearBtn = topRow.querySelector('button');
      bindInputFocus(filterInp);
      body.appendChild(topRow);

      const listWrap = document.createElement('div');
      listWrap.style.cssText = 'display:flex;flex-direction:column;gap:6px;overflow-y:auto;flex:1;';
      body.appendChild(listWrap);

      const renderClipItems = (kw = '') => {
        listWrap.innerHTML = '';
        const q = kw.trim().toLowerCase();
        const sorted = [...clipboardHistory].sort((a, b) => (b.pinned ? 1 : 0) - (a.pinned ? 1 : 0));
        const shown = q ? sorted.filter(it => textMatches(it.text, q)) : sorted;
        badgeEl.textContent = `${clipboardHistory.length}`;

        if (shown.length === 0) {
          const empty = document.createElement('div');
          empty.style.cssText = 'text-align:center;color:var(--text-sub);font-size:12px;padding:24px 8px;';
          empty.textContent = q ? '没有匹配的剪贴板记录' : '复制任意文本后将自动记录在此，点击条目即可再复制';
          listWrap.appendChild(empty);
          return;
        }

        shown.forEach(entry => {
          const row = document.createElement('div');
          row.className = 'clip-item' + (entry.pinned ? ' pinned' : '');
          const left = document.createElement('div');
          left.style.cssText = 'flex:1;min-width:0;';
          if (entry.kind === 'image') {
            const img = document.createElement('img');
            img.className = 'clip-img';
            img.alt = '剪贴板图片';
            img.dataset.src = entry.path;
            left.appendChild(img);
          } else {
            const txt = document.createElement('div');
            txt.className = 'clip-text';
            txt.textContent = entry.text;
            left.appendChild(txt);
          }
          const meta = document.createElement('div');
          meta.className = 'clip-meta';
          const extra = entry.kind === 'image'
            ? '🖼️ 图片'
            : (entry.truncated ? `⚠ 已截断（仅保留前 ${(entry.text || '').length} 字）` : '');
          meta.textContent = `${entry.pinned ? '📌 已置顶 · ' : ''}${extra ? extra + ' · ' : ''}${entry.time || ''}`;
          left.appendChild(meta);

          const ops = document.createElement('div');
          ops.className = 'clip-ops';

          // 写回系统剪贴板并给行内绿色反馈；text 为 null 表示图片条目（走 path 重建 DIB）
          const writeBack = async (text, path, okMsg) => {
            if (!invoke) {
              if (text !== null && navigator.clipboard) {
                await navigator.clipboard.writeText(text);
                showToast(okMsg);
              }
              return;
            }
            try {
              if (text === null) {
                await invoke('write_clipboard_image_file', { path });
              } else {
                await invoke('write_clipboard_text', { text });
              }
              showToast(okMsg);
              // 行内即时反馈：短暂绿色高亮，比只靠右下角 toast 更直接
              row.classList.add('copied');
              setTimeout(() => row.classList.remove('copied'), 700);
            } catch (err) {
              showToast('复制失败：' + err);
            }
          };

          const pinBtn = document.createElement('button');
          pinBtn.className = 'clip-op-btn';
          pinBtn.title = entry.pinned ? '取消置顶' : '置顶固定';
          pinBtn.textContent = entry.pinned ? '📍' : '📌';
          pinBtn.addEventListener('click', (e) => {
            e.stopPropagation();
            entry.pinned = !entry.pinned;
            saveWidgetData();
            renderClipItems(filterInp.value);
          });

          const delBtn = document.createElement('button');
          delBtn.className = 'clip-op-btn';
          delBtn.title = '删除';
          delBtn.textContent = '✕';
          delBtn.addEventListener('click', (e) => {
            e.stopPropagation();
            clipboardHistory = clipboardHistory.filter(x => x.id !== entry.id);
            saveWidgetData();
            renderClipItems(filterInp.value);
          });

          const copyBtn = document.createElement('button');
          copyBtn.className = 'clip-op-btn';
          copyBtn.title = '复制到系统剪贴板';
          copyBtn.textContent = '⧉';
          copyBtn.addEventListener('click', (e) => {
            e.stopPropagation();
            if (entry.kind === 'image') writeBack(null, entry.path, '已放到剪贴板');
            else writeBack(entry.text, null, '已放到剪贴板');
          });

          ops.appendChild(pinBtn);
          ops.appendChild(copyBtn);
          ops.appendChild(delBtn);
          row.appendChild(left);
          row.appendChild(ops);

          row.addEventListener('click', () => {
            // 拖选了片段时只复制选中内容，不把整条记录覆盖上去
            const selection = window.getSelection();
            const selText = selection ? String(selection) : '';
            if (entry.kind === 'text' && selText.trim() && selection.anchorNode && left.contains(selection.anchorNode)) {
              writeBack(selText, null, '已复制选中的内容');
              return;
            }
            if (entry.kind === 'image') writeBack(null, entry.path, '已放到剪贴板');
            else writeBack(entry.text, null, '已放到剪贴板');
          });
          listWrap.appendChild(row);
        });
        loadClipThumbs();
      };

      // 图片条目缩略图：走 clipimg 协议（Windows 上 wry 注册成 http://clipimg.localhost），
      // 后端先读磁盘缩略图缓存（clip_images/thumbs），没有才把原图缩到 256px 并落盘。
      // 页面里只留一个短 URL，不再来回传 base64
      const clipThumbUrl = (path) => {
        const name = String(path || '').split(/[\\/]/).pop() || '';
        if (!name) return '';
        const bytes = new TextEncoder().encode(name);
        let bin = '';
        for (let i = 0; i < bytes.length; i++) bin += String.fromCharCode(bytes[i]);
        return 'http://clipimg.localhost/' + btoa(bin).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
      };
      const clipThumbTip = (text) => {
        const tip = document.createElement('span');
        tip.className = 'clip-thumb-tip';
        tip.textContent = text;
        return tip;
      };
      const loadClipThumbs = () => {
        listWrap.querySelectorAll('img[data-src]').forEach(img => {
          const url = clipThumbUrl(img.dataset.src);
          if (!url) { img.replaceWith(clipThumbTip('🖼️ 图片已被清理')); return; }
          // 原图被清掉 / 解码失败：换成文字提示，别留一个破图
          img.addEventListener('error', () => { img.replaceWith(clipThumbTip('🖼️ 图片已被清理')); }, { once: true });
          img.src = url;
        });
      };

      filterInp.addEventListener('input', () => renderClipItems(filterInp.value));
      clearBtn.addEventListener('click', () => {
        const removed = clipboardHistory.filter(x => !x.pinned);
        if (!removed.length) { showToast('没有未置顶的记录可清空'); return; }
        clipboardHistory = clipboardHistory.filter(x => x.pinned);
        saveWidgetData();
        renderClipItems(filterInp.value);
        // 删除后给 5 秒反悔窗口，替代打断式确认框
        showToast(`已清空 ${removed.length} 条未置顶记录`, {
          label: '撤销',
          run: () => {
            clipboardHistory = [...removed, ...clipboardHistory];
            saveWidgetData();
            renderClipItems(filterInp.value);
          }
        });
      });
      renderClipItems();
      return;
    }

    if (wtype === 'todo') {
      const topRow = document.createElement('div');
      topRow.className = 'w-input-row';
      topRow.innerHTML = `
        <input class="w-input" placeholder="添加待办事项，按 Enter 确认..." />
        <button class="w-btn">添加</button>
      `;
      const inp = topRow.querySelector('input');
      const addBtn = topRow.querySelector('button');
      bindInputFocus(inp);
      body.appendChild(topRow);

      const listWrap = document.createElement('div');
      listWrap.style.cssText = 'display:flex;flex-direction:column;gap:6px;overflow-y:auto;flex:1;';
      body.appendChild(listWrap);

      const renderTodos = () => {
        listWrap.innerHTML = '';
        const pendingCount = todoList.filter(t => !t.done).length;
        badgeEl.textContent = `${pendingCount}/${todoList.length}`;
        if (todoList.length === 0) {
          const empty = document.createElement('div');
          empty.style.cssText = 'text-align:center;color:var(--text-sub);font-size:12px;padding:24px 8px;';
          empty.textContent = '暂无待办，上方输入添加一条吧';
          listWrap.appendChild(empty);
          return;
        }
        const sorted = [...todoList].sort((a, b) => (a.done ? 1 : 0) - (b.done ? 1 : 0));
        sorted.forEach(item => {
          const row = document.createElement('div');
          row.className = 'todo-item' + (item.done ? ' done' : '');
          const chk = document.createElement('div');
          chk.className = 'todo-chk';
          chk.textContent = item.done ? '✓' : '';
          chk.addEventListener('click', () => {
            item.done = !item.done;
            saveWidgetData();
            renderTodos();
          });
          const lbl = document.createElement('div');
          lbl.className = 'todo-label';
          lbl.textContent = item.text;
          const dueInput = document.createElement('input');
          dueInput.type = 'datetime-local';
          dueInput.className = 'todo-due-input';
          dueInput.value = item.due || '';
          dueInput.style.display = 'none';
          dueInput.addEventListener('click', (e) => e.stopPropagation());
          dueInput.addEventListener('change', () => {
            item.due = dueInput.value || null;
            item.reminded = false;
            saveWidgetData();
            renderTodos();
          });
          const dueBtn = document.createElement('button');
          dueBtn.className = 'clip-op-btn';
          const overdue = item.due && !item.done && new Date(item.due).getTime() <= Date.now();
          dueBtn.textContent = item.due ? '⏰' : '🕐';
          dueBtn.title = item.due ? `提醒时间：${String(item.due).replace('T', ' ')}（点击修改）` : '设置提醒时间';
          dueBtn.style.color = overdue ? '#f87171' : (item.due ? 'rgba(56,189,248,0.95)' : '');
          dueBtn.addEventListener('click', (e) => {
            e.stopPropagation();
            const show = dueInput.style.display === 'none';
            dueInput.style.display = show ? '' : 'none';
            if (show) dueInput.focus();
          });
          const del = document.createElement('button');
          del.className = 'clip-op-btn';
          del.textContent = '✕';
          del.addEventListener('click', () => {
            todoList = todoList.filter(t => t.id !== item.id);
            saveWidgetData();
            renderTodos();
          });
          row.appendChild(chk);
          row.appendChild(lbl);
          row.appendChild(dueBtn);
          row.appendChild(dueInput);
          row.appendChild(del);
          listWrap.appendChild(row);
        });
      };

      const addTodo = () => {
        const val = inp.value.trim();
        if (!val) return;
        todoList.unshift({ id: Date.now(), text: val, done: false });
        inp.value = '';
        saveWidgetData();
        renderTodos();
      };
      addBtn.addEventListener('click', addTodo);
      inp.addEventListener('keydown', (e) => { if (e.key === 'Enter') addTodo(); });
      renderTodos();
      return;
    }

    if (wtype === 'note') {
      const note = activeNote();
      badgeEl.textContent = `${(note.text || '').length}字`;

      // 笔签条：每条随记一个页签，末尾「＋」新建
      const tabs = document.createElement('div');
      tabs.style.cssText = 'display:flex;gap:4px;overflow-x:auto;flex:none;padding-bottom:2px;';
      noteData.notes.forEach((n, idx) => {
        const tab = document.createElement('button');
        tab.className = 'w-btn subtle';
        const isActive = n.id === noteData.activeId;
        tab.style.cssText = `padding:2px 8px;font-size:11px;flex:none;${isActive ? 'background:rgba(255,255,255,0.22);' : ''}`;
        tab.textContent = (n.text || '').split(/\r?\n/)[0].trim().slice(0, 8) || `随记 ${idx + 1}`;
        tab.addEventListener('click', () => {
          if (noteData.activeId === n.id) return;
          noteData.activeId = n.id;
          saveWidgetData();
          renderDesktop(searchInput.value);
        });
        tabs.appendChild(tab);
      });
      const addTabBtn = document.createElement('button');
      addTabBtn.className = 'w-btn subtle';
      addTabBtn.style.cssText = 'padding:2px 8px;font-size:11px;flex:none;';
      addTabBtn.title = '新建一条随记';
      addTabBtn.textContent = '＋';
      addTabBtn.addEventListener('click', () => {
        const id = Date.now();
        noteData.notes.push({ id, text: '', ts: Date.now() });
        noteData.activeId = id;
        saveWidgetData();
        renderDesktop(searchInput.value);
      });
      tabs.appendChild(addTabBtn);
      body.appendChild(tabs);

      const ta = document.createElement('textarea');
      ta.className = 'note-area';
      ta.placeholder = '随手记录灵感、链接或临时文本...';
      ta.value = note.text || '';
      bindInputFocus(ta);
      body.appendChild(ta);

      const foot = document.createElement('div');
      foot.className = 'note-footer';
      foot.innerHTML = `
        <label class="note-autoclip">
          <input type="checkbox" ${noteData.autoClip ? 'checked' : ''} />
          <span>自动追加剪贴板</span>
        </label>
        <div class="note-foot-btns">
          <button class="w-btn subtle" data-act="del">🗑 删除本条</button>
          <button class="w-btn" data-act="export" title="保存到桌面「新建文件」文件夹">📄 转为文件</button>
        </div>
      `;
      const chk = foot.querySelector('input');
      chk.addEventListener('change', () => {
        noteData.autoClip = chk.checked;
        saveWidgetData();
        syncClipboardBackendState();
        showToast(chk.checked ? '已开启随记自动追加剪贴板' : '已关闭随记自动追加剪贴板');
      });
      foot.querySelector('[data-act="del"]').addEventListener('click', () => {
        if (noteData.notes.length <= 1) {
          // 只剩一条时等价于清空正文，同样给撤销机会
          const prevText = noteData.notes[0].text || '';
          if (!prevText) return;
          noteData.notes[0].text = '';
          badgeEl.textContent = '0字';
          ta.value = '';
          saveWidgetData();
          showToast('已清空当前随记', {
            label: '撤销',
            run: () => {
              activeNote().text = prevText;
              saveWidgetData();
              renderDesktop(searchInput.value);
            }
          });
          return;
        }
        const removedNote = activeNote();
        const removedTitle = (removedNote.text || '').split(/\r?\n/)[0].trim().slice(0, 8) || '随记';
        noteData.notes = noteData.notes.filter(n => n.id !== noteData.activeId);
        noteData.activeId = noteData.notes[0].id;
        saveWidgetData();
        renderDesktop(searchInput.value);
        showToast(`已删除「${removedTitle}」`, {
          label: '撤销',
          run: () => {
            noteData.notes.push(removedNote);
            noteData.activeId = removedNote.id;
            saveWidgetData();
            renderDesktop(searchInput.value);
          }
        });
      });
      foot.querySelector('[data-act="export"]').addEventListener('click', async () => {
        const content = ta.value.trim();
        if (!content) { showToast('随记内容为空'); return; }
        if (!invoke) return;
        try {
          const firstLine = content.split(/\r?\n/)[0].slice(0, 20) || '桌面随记';
          const saved = await invoke('save_note_to_bundle', { title: firstLine, content });
          showToast('已导出至「新建文件」文件夹', {
            label: '打开',
            run: () => invoke('open_item', { path: saved })
          });
          await init();
        } catch (e) {
          showToast('导出失败：' + e);
        }
      });
      ta.addEventListener('input', () => {
        note.text = ta.value;
        badgeEl.textContent = `${ta.value.length}字`;
        saveWidgetData();
      });
      body.appendChild(foot);
      return;
    }

    if (wtype === 'weather') {
      badgeEl.textContent = '自动定位';
      badgeEl.style.cursor = 'pointer';
      badgeEl.title = '点击选择城市';
      const wrap = document.createElement('div');
      wrap.style.cssText = 'display:flex;flex-direction:column;gap:8px;';
      body.appendChild(wrap);

      // 点击城市徽标弹出选城面板：搜索任意城市 / 常用城市一键切换 / 自动跟随网络位置
      const PRESET_CITIES = [
        ['中山市古镇镇(家)', '中山市古镇镇', 22.654, 113.181],
        ['北京', '北京', 39.9042, 116.4074], ['上海', '上海', 31.2304, 121.4737], ['广州', '广州', 23.1291, 113.264],
        ['深圳', '深圳', 22.5431, 114.0579], ['杭州', '杭州', 30.2741, 120.1551], ['成都', '成都', 30.5728, 104.0668],
        ['武汉', '武汉', 30.5928, 114.3055], ['西安', '西安', 34.3416, 108.9398], ['重庆', '重庆', 29.5630, 106.5516],
        ['南京', '南京', 32.0603, 118.7969], ['天津', '天津', 39.3434, 117.3616], ['长沙', '长沙', 28.2282, 112.9388],
        ['厦门', '厦门', 24.4798, 118.0894], ['青岛', '青岛', 36.0671, 120.3826], ['昆明', '昆明', 24.8801, 102.8329],
        ['三亚', '三亚', 18.2528, 109.5119], ['哈尔滨', '哈尔滨', 45.8038, 126.5349], ['香港', '香港', 22.3193, 114.1694],
        ['澳门', '澳门', 22.1987, 113.5439], ['台北', '台北', 25.0330, 121.5654]
      ];
      const pickerFetchWithTimeout = (url, ms) => {
        const ctrl = new AbortController();
        const timer = setTimeout(() => ctrl.abort(), ms);
        return fetch(url, { signal: ctrl.signal }).finally(() => clearTimeout(timer));
      };
      const applyLocation = async (location, label) => {
        const ok = location && Number.isFinite(Number(location.lat)) && Number.isFinite(Number(location.lon));
        if (ok) localStorage.setItem('deskaura_weather_location', JSON.stringify(location));
        else localStorage.removeItem('deskaura_weather_location');
        renderWeatherUI(weatherCache, true);
        const prevTs = (weatherCache && weatherCache.ts) || 0;
        const fresh = await fetchWeatherData(true);
        renderWeatherUI(fresh, false);
        // 成功时 fetchWeatherData 内部已用失败提示兜底，这里只在数据确实更新了才报成功
        if (fresh && fresh.ts !== prevTs) showToast(label);
      };
      const pickerWrap = document.createElement('div');
      pickerWrap.style.cssText = 'display:none;flex-direction:column;gap:6px;padding:8px;border-radius:10px;background:rgba(255,255,255,0.08);border:1px solid rgba(255,255,255,0.14);';
      body.insertBefore(pickerWrap, wrap);
      badgeEl.addEventListener('click', (e) => {
        e.stopPropagation();
        const willShow = pickerWrap.style.display === 'none';
        pickerWrap.style.display = willShow ? 'flex' : 'none';
        if (willShow) refreshCityActive();
      });
      const searchRow = document.createElement('div');
      searchRow.className = 'w-input-row';
      searchRow.innerHTML = `<input class="w-input w-input-shrink" placeholder="搜索城市名(支持中文,如:古镇)" /><button class="w-btn subtle">搜索</button>`;
      pickerWrap.appendChild(searchRow);
      const searchInput = searchRow.querySelector('input');
      bindInputFocus(searchInput);
      const resultList = document.createElement('div');
      resultList.style.cssText = 'display:flex;flex-direction:column;gap:4px;max-height:150px;overflow-y:auto;';
      pickerWrap.appendChild(resultList);
      const addRow = (text, onClick) => {
        const row = document.createElement('div');
        row.style.cssText = 'padding:5px 8px;border-radius:8px;cursor:pointer;font-size:12px;background:rgba(255,255,255,0.05);';
        row.textContent = text;
        row.addEventListener('click', onClick);
        resultList.appendChild(row);
      };
      const doSearch = async () => {
        const q = searchInput.value.trim();
        resultList.innerHTML = '';
        if (!q) return;
        addRow('搜索中…', () => {});
        try {
          const res = await pickerFetchWithTimeout(`https://geocoding-api.open-meteo.com/v1/search?name=${encodeURIComponent(q)}&count=8&language=zh&format=json`, 6000);
          const json = await res.json();
          const results = json.results || [];
          // 排序：国内结果优先，其后按离参考点（手动选的城市，没选过则用家乡古镇镇）
          // 由近到远排 —— 否则搜「古镇」会先命中广西的同名镇
          let refLat = WEATHER_HOME.lat, refLon = WEATHER_HOME.lon;
          try {
            const m = JSON.parse(localStorage.getItem('deskaura_weather_location') || 'null');
            if (m && Number.isFinite(Number(m.lat)) && Number.isFinite(Number(m.lon))) { refLat = Number(m.lat); refLon = Number(m.lon); }
          } catch (_) {}
          const cnRank = (r) => (r.country_code === 'CN' || r.country === '中国' ? 0 : 1);
          results.sort((a, b) =>
            (cnRank(a) - cnRank(b)) ||
            (haversineKm(refLat, refLon, a.latitude, a.longitude) - haversineKm(refLat, refLon, b.latitude, b.longitude))
          );
          resultList.innerHTML = '';
          if (!results.length) { addRow('没有找到「' + q + '」', () => {}); return; }
          results.forEach(r => {
            addRow(r.name + (r.admin1 ? ' · ' + r.admin1 : '') + (r.country ? ' · ' + r.country : ''), () => {
              applyLocation({ city: r.name + (r.admin1 ? '·' + r.admin1 : ''), lat: r.latitude, lon: r.longitude }, '已切换到 ' + r.name);
              pickerWrap.style.display = 'none';
            });
          });
        } catch (_) {
          resultList.innerHTML = '';
          addRow('搜索失败，请检查网络', () => {});
        }
      };
      searchRow.querySelector('button').addEventListener('click', doSearch);
      searchInput.addEventListener('keydown', (e) => { if (e.key === 'Enter') doSearch(); });
      const quickWrap = document.createElement('div');
      quickWrap.style.cssText = 'display:flex;flex-direction:column;gap:5px;';
      const quickLabel = (text) => {
        const l = document.createElement('div');
        l.style.cssText = 'font-size:10px;color:var(--text-sub);opacity:.85;';
        l.textContent = text;
        return l;
      };
      const autoRow = document.createElement('div');
      autoRow.style.cssText = 'display:flex;';
      const quickRow = document.createElement('div');
      quickRow.style.cssText = 'display:flex;flex-wrap:wrap;gap:4px;';
      const quickBtn = (target, text, onClick) => {
        const b = document.createElement('button');
        b.className = 'w-btn subtle';
        b.style.cssText = 'padding:2px 8px;font-size:11px;';
        b.textContent = text;
        b.addEventListener('click', onClick);
        target.appendChild(b);
        return b;
      };
      const autoBtn = quickBtn(autoRow, '📍 自动跟随网络位置', async () => {
        await applyLocation(null, '已切换为自动定位');
        pickerWrap.style.display = 'none';
      });
      PRESET_CITIES.forEach(([display, name, la, lo]) => {
        const b = quickBtn(quickRow, display, async () => {
          await applyLocation({ city: name, lat: la, lon: lo }, '已切换到 ' + name);
          pickerWrap.style.display = 'none';
        });
        b.dataset.city = name;
      });
      // 打开面板时标记当前生效来源：没设手动城市高亮「自动跟随」，否则匹配城市按钮高亮
      const refreshCityActive = () => {
        const cur = weatherCache && weatherCache.city;
        const manualSet = !!localStorage.getItem('deskaura_weather_location');
        autoBtn.style.background = !manualSet ? 'rgba(56,189,248,0.35)' : '';
        autoBtn.style.borderColor = !manualSet ? 'rgba(56,189,248,0.55)' : '';
        autoBtn.style.color = !manualSet ? '#fff' : '';
        quickRow.querySelectorAll('button[data-city]').forEach(b => {
          const hit = cur && (b.dataset.city === cur || cur.startsWith(b.dataset.city));
          b.style.background = hit ? 'rgba(56,189,248,0.35)' : '';
          b.style.borderColor = hit ? 'rgba(56,189,248,0.55)' : '';
          b.style.color = hit ? '#fff' : '';
        });
      };
      quickWrap.appendChild(quickLabel('定位方式'));
      quickWrap.appendChild(autoRow);
      quickWrap.appendChild(quickLabel('常用城市'));
      quickWrap.appendChild(quickRow);
      pickerWrap.appendChild(quickWrap);

      const scheduleWeatherAutoRefresh = (myGen) => {
        if (myGen !== weatherRenderGen) return;
        if (weatherAutoTimer) clearTimeout(weatherAutoTimer);
        // 缓存满 30 分钟后自动后台拉新；拉取失败 1 分钟后重试（fetchWeatherData 非强制时不弹提示）
        const age = Date.now() - ((weatherCache && weatherCache.ts) || 0);
        const wait = Math.max(60 * 1000, 30 * 60 * 1000 - age);
        weatherAutoTimer = setTimeout(async () => {
          if (myGen !== weatherRenderGen) return;
          const prevTs = (weatherCache && weatherCache.ts) || 0;
          const fresh = await fetchWeatherData(false);
          if (fresh && fresh.ts !== prevTs) renderWeatherUI(fresh, false); // 渲染成功分支会排下一次
          else scheduleWeatherAutoRefresh(myGen); // 失败保留旧数据，稍后重试
        }, wait);
      };

      const renderWeatherUI = (data, loading = false) => {
        if (!data || !data.current) {
          wrap.innerHTML = `<div class="w-empty">
              <div>${loading ? '正在获取实时天气…' : '暂未获取到天气数据'}</div>
              <button class="w-btn subtle retry-weather w-retry-btn">🔄 重新获取</button>
            </div>`;
          // 之前这里只写「点击右上刷新重试」，但无数据时右上角根本没有按钮，
          // 用户点哪儿都没反应 —— 现在把可点的重试按钮直接放在提示下面
          const retry = wrap.querySelector('.retry-weather');
          if (retry) retry.addEventListener('click', async () => {
            if (retry.disabled) return;
            retry.disabled = true;
            retry.textContent = '获取中…';
            const fresh = await fetchWeatherData(true);
            renderWeatherUI(fresh, false);
            if (!fresh || !fresh.current) showToast('获取失败，请检查网络或在设置里填写城市坐标');
          });
          return;
        }
        badgeEl.textContent = data.city || '实时';
        const cur = data.current;
        const [ico, desc] = decodeWmo(cur.weather_code);
        const daysHtml = (data.daily?.time || []).slice(0, 5).map((dStr, idx) => {
          const code = data.daily.weather_code?.[idx] ?? 1;
          const [dIco] = decodeWmo(code);
          const maxT = Math.round(data.daily.temperature_2m_max?.[idx] ?? 0);
          const minT = Math.round(data.daily.temperature_2m_min?.[idx] ?? 0);
          // 日期字符串来自外部天气接口，转义后再进 innerHTML
          const label = idx === 0 ? '今天' : escHtml(String(dStr).slice(5));
          return `<div class="w-day-card"><span class="w-day-label">${label}</span><span class="w-day-ico">${dIco}</span><span>${minT}°~${maxT}°</span></div>`;
        }).join('');
        const up = data.ts ? new Date(data.ts) : null;
        const upStr = up ? `更新于 ${String(up.getHours()).padStart(2, '0')}:${String(up.getMinutes()).padStart(2, '0')}` : '';

        wrap.innerHTML = `
          <div class="weather-hero">
            <div>
              <div class="weather-temp">${Math.round(cur.temperature_2m)}°C</div>
              <div class="weather-desc">${escHtml(desc)} · 湿度 ${cur.relative_humidity_2m}% · 风速 ${cur.wind_speed_10m}km/h</div>
              ${upStr ? `<div class="weather-updated">${escHtml(upStr)}</div>` : ''}
            </div>
            <div class="weather-side">
              <div class="weather-icon-big">${ico}</div>
              <button class="w-btn subtle w-refresh-mini">🔄 刷新</button>
            </div>
          </div>
          <div class="weather-days">${daysHtml}</div>
        `;
        wrap.querySelector('button').addEventListener('click', async () => {
          const prevTs = (weatherCache && weatherCache.ts) || 0;
          renderWeatherUI(weatherCache, true);
          const fresh = await fetchWeatherData(true);
          renderWeatherUI(fresh, false);
          // 失败时 fetchWeatherData 内部已提示过，别再用「天气已更新」盖掉
          if (fresh && fresh.ts !== prevTs) showToast('天气已更新');
        });
        const myGen = ++weatherRenderGen;
        scheduleWeatherAutoRefresh(myGen);
      };

      renderWeatherUI(weatherCache, true);
      fetchWeatherData(false).then(d => renderWeatherUI(d, false));
    }
  }

  // 同一个名字的全拼 / 首字母只算一次。盒内筛选和命令面板的桌面分组
  // 每次按键都会对全部条目跑 textMatches，不缓存的话每个汉字都要再查一遍拼音表。
  const matchKeyCache = new Map();
  function cachedMatchKeys(text) {
    const s = text || '';
    const hit = matchKeyCache.get(s);
    if (hit) return hit;
    const keys = {
      initials: (typeof window.daInitials === 'function' ? window.daInitials(s) : '').replace(/\s+/g, '').toLowerCase(),
      py: (typeof window.daPinyin === 'function' ? window.daPinyin(s) : '').replace(/\s+/g, '')
    };
    if (matchKeyCache.size > 4000) matchKeyCache.clear();
    matchKeyCache.set(s, keys);
    return keys;
  }

  // 搜索匹配：原文包含 或 拼音首字母包含（q 为纯字母时）
  function textMatches(text, q) {
    if (!q) return true;
    const lower = (text || '').toLowerCase();
    if (lower.includes(q)) return true;
    if (/^[a-z]+$/.test(q)) {
      const keys = cachedMatchKeys(text);
      // 首字母表里汉字是大写、查询是小写，不折成小写就永远匹配不上（之前 mg 搜不到就是这个原因）
      if (keys.initials.includes(q)) return true;
      // 全拼：打 mangguo 也能搜到芒果（ü 在表里记作 u，输入法习惯打 v，这里折一次）
      if (keys.py.includes(q)) return true;
      if (q.includes('v') && keys.py.includes(q.replace(/v/g, 'u'))) return true;
    }
    return false;
  }
