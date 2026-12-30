(function () {
  if (globalThis.__coggg_cdp) return globalThis.__coggg_cdp;
  var objects = new Map();
  var next = 1;
  var done = new Map();
  var nextPending = 1;
  var called = [];
  function keep(v) {
    var id = String(next++);
    objects.set(id, v);
    return id;
  }
  function find(id) {
    if (!objects.has(id)) throw new Error('Could not find object with given id');
    return objects.get(id);
  }
  function kindOf(v) {
    try {
      if (typeof Node !== 'undefined' && v instanceof Node) return 'node';
      if (Array.isArray(v)) return 'array';
      if (v instanceof Error) return 'error';
      if (v instanceof RegExp) return 'regexp';
      if (v instanceof Date) return 'date';
      if (typeof Map !== 'undefined' && v instanceof Map) return 'map';
      if (typeof Set !== 'undefined' && v instanceof Set) return 'set';
      if (typeof Promise !== 'undefined' && v instanceof Promise) return 'promise';
      if (typeof NodeList !== 'undefined' && v instanceof NodeList) return 'array';
      if (typeof HTMLCollection !== 'undefined' && v instanceof HTMLCollection) return 'array';
    } catch (e) {}
    return undefined;
  }
  function described(v) {
    var t = typeof v;
    if (v === null) return { type: 'object', subtype: 'null', value: null };
    if (t === 'undefined') return { type: 'undefined' };
    if (t === 'number') {
      if (Object.is(v, -0)) return { type: t, unserializableValue: '-0', description: '-0' };
      if (!isFinite(v)) return { type: t, unserializableValue: String(v), description: String(v) };
      return { type: t, value: v, description: String(v) };
    }
    if (t === 'bigint') return { type: t, unserializableValue: String(v) + 'n', description: String(v) + 'n' };
    if (t === 'string' || t === 'boolean') return { type: t, value: v };
    if (t === 'symbol') return { type: t, description: String(v), objectId: keep(v) };
    var r = { type: t === 'function' ? 'function' : 'object', objectId: keep(v) };
    try {
      r.className = (v.constructor && v.constructor.name) || 'Object';
    } catch (e) {
      r.className = 'Object';
    }
    if (t === 'function') {
      r.className = 'Function';
      try {
        r.description = Function.prototype.toString.call(v);
      } catch (e) {
        r.description = 'function';
      }
      return r;
    }
    var sub = kindOf(v);
    if (sub) r.subtype = sub;
    if (sub === 'node') {
      var name = (v.localName || v.nodeName || '').toLowerCase();
      r.description = name + (v.id ? '#' + v.id : '');
    } else if (sub === 'array') {
      r.description = r.className + '(' + v.length + ')';
    } else if (sub === 'error') {
      r.description = v.stack || String(v);
    } else {
      r.description = r.className;
    }
    return r;
  }
  function plain(v) {
    var t = typeof v;
    if (t === 'undefined') return { type: 'undefined' };
    if (v === null) return { type: 'object', subtype: 'null', value: null };
    if (t === 'number' && (!isFinite(v) || Object.is(v, -0))) return described(v);
    if (t === 'bigint') return described(v);
    if (t === 'function' || t === 'symbol') return { type: t, description: String(v) };
    var j = JSON.stringify(v);
    var r = { type: t, value: j === undefined ? undefined : JSON.parse(j) };
    var sub = t === 'object' ? kindOf(v) : undefined;
    if (sub) r.subtype = sub;
    return r;
  }
  function argument(a) {
    if (!a) return undefined;
    if ('objectId' in a) return find(a.objectId);
    if ('unserializableValue' in a) {
      var u = a.unserializableValue;
      if (u === 'NaN') return NaN;
      if (u === 'Infinity') return Infinity;
      if (u === '-Infinity') return -Infinity;
      if (u === '-0') return -0;
      if (/n$/.test(u)) return BigInt(u.slice(0, -1));
      return undefined;
    }
    if ('value' in a) return a.value;
    return undefined;
  }
  function failed(e) {
    var ex;
    try {
      ex = described(e);
    } catch (x) {
      ex = { type: 'string', value: String(e) };
    }
    if (ex.type === 'object' && ex.subtype !== 'error') {
      ex.subtype = 'error';
      ex.description = String(e);
    }
    return {
      exceptionDetails: {
        exceptionId: 1,
        text: 'Uncaught',
        lineNumber: 0,
        columnNumber: 0,
        exception: ex,
      },
    };
  }
  function finished(v, byValue) {
    return { result: byValue ? plain(v) : described(v) };
  }
  function settled(v, byValue, wait) {
    if (wait && v && typeof v.then === 'function') {
      var n = nextPending++;
      v.then(
        function (x) {
          try {
            done.set(n, JSON.stringify(finished(x, byValue)));
          } catch (e) {
            done.set(n, JSON.stringify(failed(e)));
          }
        },
        function (e) {
          done.set(n, JSON.stringify(failed(e)));
        }
      );
      return { pending: n };
    }
    return finished(v, byValue);
  }
  function rect(r) {
    return [r.left, r.top, r.right, r.top, r.right, r.bottom, r.left, r.bottom];
  }
  function px(s, side) {
    return parseFloat(s[side]) || 0;
  }
  var C = {
    call: function (fn, self, args, byValue, wait) {
      try {
        var f = (0, eval)('(' + fn + ')');
        var me = self ? find(self) : undefined;
        return JSON.stringify(settled(f.apply(me, args.map(argument)), byValue, wait));
      } catch (e) {
        return JSON.stringify(failed(e));
      }
    },
    evaluate: function (code, byValue, wait) {
      try {
        return JSON.stringify(settled((0, eval)(code), byValue, wait));
      } catch (e) {
        return JSON.stringify(failed(e));
      }
    },
    take: function (n) {
      var d = done.get(n);
      if (d === undefined) return '';
      done.delete(n);
      return d;
    },
    release: function (id) {
      objects.delete(id);
    },
    forget: function () {
      objects.clear();
    },
    properties: function (id, own) {
      var o = find(id);
      var out = [];
      var names = Object.getOwnPropertyNames(o);
      for (var i = 0; i < names.length; i++) {
        var k = names[i];
        var d = Object.getOwnPropertyDescriptor(o, k) || {};
        var p = { name: k, enumerable: !!d.enumerable, configurable: !!d.configurable, isOwn: true };
        if ('value' in d) {
          p.value = described(d.value);
          p.writable = !!d.writable;
        } else {
          if (d.get) p.get = described(d.get);
          if (d.set) p.set = described(d.set);
        }
        out.push(p);
      }
      return JSON.stringify({ result: out });
    },
    quads: function (id) {
      var el = find(id);
      if (!el.getClientRects) throw new Error('Node does not have a layout object');
      var rs = el.getClientRects();
      var out = [];
      for (var i = 0; i < rs.length; i++) {
        if (rs[i].width > 0 && rs[i].height > 0) out.push(rect(rs[i]));
      }
      if (!out.length) {
        var b = el.getBoundingClientRect();
        if (b.width > 0 || b.height > 0) out.push(rect(b));
      }
      return JSON.stringify({ quads: out });
    },
    box: function (id) {
      var el = find(id);
      if (!el.getBoundingClientRect) throw new Error('Could not compute box model.');
      var b = el.getBoundingClientRect();
      var s = getComputedStyle(el);
      var border = [b.left, b.top, b.right, b.top, b.right, b.bottom, b.left, b.bottom];
      function inset(q, t, r, bo, l) {
        return [q[0] + l, q[1] + t, q[2] - r, q[3] + t, q[4] - r, q[5] - bo, q[6] + l, q[7] - bo];
      }
      var padding = inset(border, px(s, 'borderTopWidth'), px(s, 'borderRightWidth'), px(s, 'borderBottomWidth'), px(s, 'borderLeftWidth'));
      var content = inset(padding, px(s, 'paddingTop'), px(s, 'paddingRight'), px(s, 'paddingBottom'), px(s, 'paddingLeft'));
      var margin = inset(border, -px(s, 'marginTop'), -px(s, 'marginRight'), -px(s, 'marginBottom'), -px(s, 'marginLeft'));
      return JSON.stringify({
        model: { content: content, padding: padding, border: border, margin: margin, width: b.width, height: b.height },
      });
    },
    node: function (id, frame) {
      var n = find(id);
      var attrs = [];
      if (n.attributes) {
        for (var i = 0; i < n.attributes.length; i++) attrs.push(n.attributes[i].name, n.attributes[i].value);
      }
      var d = {
        nodeId: Number(id),
        backendNodeId: Number(id),
        nodeType: n.nodeType,
        nodeName: n.nodeName,
        localName: n.localName || '',
        nodeValue: n.nodeValue || '',
        childNodeCount: n.childNodes ? n.childNodes.length : 0,
        attributes: attrs,
      };
      if (n.nodeType === 9) d.frameId = frame;
      if (n.nodeType === 9) d.documentURL = String(location.href);
      if (n.contentDocument !== undefined) d.frameId = frame;
      return JSON.stringify({ node: d });
    },
    byNumber: function (n) {
      return JSON.stringify({ object: described(find(String(n))) });
    },
    show: function (id) {
      var el = find(id);
      if (el.nodeType !== 1) el = el.parentElement;
      if (!el) throw new Error('Node is detached from document');
      var r = el.getBoundingClientRect();
      var inside = r.top >= 0 && r.left >= 0 && r.bottom <= innerHeight && r.right <= innerWidth;
      if (!inside) el.scrollIntoView({ block: 'center', inline: 'center' });
      return '{}';
    },
    files: function (id, names) {
      throw new Error('Choosing files is not supported');
    },
    bind: function (name) {
      globalThis[name] = function (payload) {
        called.push([name, String(payload)]);
      };
      return '{}';
    },
    calls: function () {
      var c = called;
      called = [];
      return JSON.stringify(c);
    },
    metrics: function () {
      var e = document.documentElement;
      var w = Math.max(e ? e.scrollWidth : 0, innerWidth);
      var h = Math.max(e ? e.scrollHeight : 0, innerHeight);
      var view = { pageX: scrollX, pageY: scrollY, clientWidth: innerWidth, clientHeight: innerHeight };
      return JSON.stringify({
        layoutViewport: view,
        visualViewport: { offsetX: 0, offsetY: 0, pageX: scrollX, pageY: scrollY, clientWidth: innerWidth, clientHeight: innerHeight, scale: 1, zoom: 1 },
        contentSize: { x: 0, y: 0, width: w, height: h },
        cssLayoutViewport: view,
        cssVisualViewport: { offsetX: 0, offsetY: 0, pageX: scrollX, pageY: scrollY, clientWidth: innerWidth, clientHeight: innerHeight, scale: 1, zoom: 1 },
        cssContentSize: { x: 0, y: 0, width: w, height: h },
      });
    },
    scrolled: function () {
      return JSON.stringify([scrollX, scrollY]);
    },
  };
  Object.defineProperty(globalThis, '__coggg_cdp', { value: C, enumerable: false, configurable: true });
  return C;
})()
