// DeskAura 前端 天气数据拉取
// 由 index.html 的内联脚本按原顺序拆出；各段共享同一个全局作用域，必须按 index.html 里的顺序加载。
// 行内容保持原样（含两格缩进），因为跨行模板字符串对空白敏感。

  declareModule('weather', ['state']);

  // ================= 天气数据拉取（Open-Meteo + IP 自动定位，30 分钟缓存） =================
  const WMO_MAP = {
    0: ['☀️', '晴朗'], 1: ['🌤️', '大部晴朗'], 2: ['⛅', '多云'], 3: ['☁️', '阴天'],
    45: ['🌫️', '雾'], 48: ['🌫️', '雾凇'],
    51: ['🌦️', '小毛毛雨'], 53: ['🌦️', '毛毛雨'], 55: ['🌧️', '浓毛毛雨'],
    61: ['🌧️', '小雨'], 63: ['🌧️', '中雨'], 65: ['🌧️', '大雨'],
    71: ['🌨️', '小雪'], 73: ['🌨️', '中雪'], 75: ['❄️', '大雪'],
    80: ['🌦️', '阵雨'], 81: ['🌧️', '强阵雨'], 82: ['⛈️', '暴雨'],
    95: ['⛈️', '雷阵雨'], 96: ['⛈️', '雷雨伴冰雹'], 99: ['⛈️', '强雷暴']
  };
  function decodeWmo(code) { return WMO_MAP[code] || ['⛅', '多云']; }

  async function fetchWeatherData(force = false) {
    const now = Date.now();
    // 「本地城市」「广州市」都是旧版占位/错误 IP 定位的遗留，视为过期强制刷新
    const cacheIsPlaceholder = weatherCache && ['本地城市', '广州市'].includes(weatherCache.city);
    if (!force && weatherCache && !cacheIsPlaceholder && now - weatherCache.ts < 30 * 60 * 1000) {
      return weatherCache;
    }
    // 带超时的 fetch：ipwho.is / open-meteo 在部分网络下会一直挂住，
    // 没有超时就会永远停在「正在获取实时天气…」，看起来像格子坏了
    const fetchWithTimeout = (url, ms) => {
      const ctrl = new AbortController();
      const timer = setTimeout(() => ctrl.abort(), ms);
      return fetch(url, { signal: ctrl.signal }).finally(() => clearTimeout(timer));
    };
    try {
      // 定位优先级：设置页手动坐标 > IP 定位（带家乡校正）> 内置位置。
      // IP 定位只能到市级：命中家乡规则（城市名匹配或离古镇 <60km）视为在家（古镇镇），
      // 其他城市照常采信；两个源都失败时回到内置位置。
      let lat = WEATHER_HOME.lat, lon = WEATHER_HOME.lon, city = WEATHER_HOME.city;
      let manual = null;
      try { manual = JSON.parse(localStorage.getItem('deskaura_weather_location') || 'null'); } catch (_) {}
      const hasManual = manual && Number.isFinite(Number(manual.lat)) && Number.isFinite(Number(manual.lon)) && manual.lat !== '' && manual.lon !== '';
      if (hasManual) {
        lat = Number(manual.lat);
        lon = Number(manual.lon);
        city = manual.city || '自定义城市';
      } else {
        // IP 定位：默认开启，可在设置页关掉（关掉后只用手动坐标或内置位置，不再对外发 IP）。
        // 结果缓存 24 小时 —— 天气每 30 分钟刷新一次，没必要每次都把 IP 交给定位服务。
        const ipGeoOn = localStorage.getItem('deskaura_weather_ip_geo') !== '0';
        let geo = null;
        if (ipGeoOn) {
          try {
            const cached = JSON.parse(localStorage.getItem('deskaura_weather_geo_cache') || 'null');
            if (cached && Number.isFinite(cached.lat) && Number.isFinite(cached.lon)
              && now - cached.ts < 24 * 3600 * 1000) {
              geo = cached;
            }
          } catch (_) {}
          // 只走 HTTPS：明文 HTTP 会把用户 IP 裸露给链路上的任何一跳
          if (!geo) {
            try {
              const geoRes = await fetchWithTimeout('https://ip-api.com/json/?lang=zh-CN&fields=status,city,lat,lon', 4000);
              if (geoRes.ok) {
                const j = await geoRes.json();
                if (j && j.status === 'success' && typeof j.lat === 'number') {
                  geo = { city: j.city || '', lat: j.lat, lon: j.lon };
                }
              }
            } catch (_) {}
          }
          if (!geo) {
            try {
              const geoRes = await fetchWithTimeout('https://ipwho.is/', 4000);
              if (geoRes.ok) {
                const j = await geoRes.json();
                if (j && j.success !== false && typeof j.latitude === 'number') {
                  geo = { city: j.city || j.region || '', lat: j.latitude, lon: j.longitude };
                }
              }
            } catch (_) {}
          }
          if (geo) {
            try {
              localStorage.setItem('deskaura_weather_geo_cache', JSON.stringify({ ts: now, city: geo.city, lat: geo.lat, lon: geo.lon }));
            } catch (_) {}
          }
        }
        if (geo) {
          if (isHomeLocation(geo.city, geo.lat, geo.lon)) {
            city = WEATHER_HOME.city; lat = WEATHER_HOME.lat; lon = WEATHER_HOME.lon;
          } else {
            city = geo.city || city; lat = geo.lat; lon = geo.lon;
          }
        }
      }

      const wUrl = `https://api.open-meteo.com/v1/forecast?latitude=${lat}&longitude=${lon}&current=temperature_2m,relative_humidity_2m,weather_code,wind_speed_10m&daily=weather_code,temperature_2m_max,temperature_2m_min&timezone=auto&forecast_days=5`;
      const wRes = await fetchWithTimeout(wUrl, 8000);
      if (!wRes.ok) throw new Error('weather api error');
      const wJson = await wRes.json();
      weatherCache = {
        ts: now,
        city,
        current: wJson.current,
        daily: wJson.daily
      };
      saveWidgetData();
      return weatherCache;
    } catch (e) {
      // 失败时保留旧缓存继续显示，但主动刷新（手动刷新/切城市）要让用户知道拿到的还是旧数据；
      // 后台自动刷新失败则保持安静，靠「更新于」时间戳体现数据新旧
      if (force) showToast('天气获取失败，当前显示的仍是旧数据');
      return weatherCache;
    }
  }
