// DeskAura 前端模块登记表（增量模块化第一步）
//
// 背景：前端仍是经典脚本，11 个文件共享同一个全局作用域、靠 index.html 的加载顺序
// 隐式耦合。这里把「谁是模块、依赖谁」变成显式声明，并在启动末尾统一校验，
// 让「少加载一个文件 / 改名漏改 / 顺序错位」在启动时立刻报错，而不是某个功能点
// 莫名其妙地失效。后续若要继续迁移到 ES Module，这份依赖表可直接作为拆分依据。
(function () {
  const modules = {};
  window.DeskAura = window.DeskAura || {};
  window.DeskAura.modules = modules;

  window.declareModule = function (name, requires) {
    if (!name) throw new Error('declareModule 缺少模块名');
    if (modules[name]) throw new Error('模块重复声明：' + name);
    modules[name] = {
      name,
      requires: Array.isArray(requires) ? requires.slice() : []
    };
  };

  window.verifyModules = function () {
    const problems = [];
    Object.values(modules).forEach((m) => {
      m.requires.forEach((dep) => {
        // 'modules' 指的就是这张登记表自己（不是另一个脚本），lint 对它同样放行；
        // 少了这一句，state / settings 声明的依赖就会让校验在启动末尾必抛异常
        if (dep === 'modules') return;
        if (!modules[dep]) problems.push(m.name + ' 依赖的模块未声明：' + dep);
      });
    });
    if (problems.length) {
      throw new Error('模块依赖校验失败：' + problems.join('；'));
    }
    return Object.keys(modules);
  };
})();
