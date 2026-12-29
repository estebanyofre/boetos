const mode = process.argv[2];
let ready = false;
require('node:readline').createInterface({input: process.stdin}).on('line', line => {
  const {method, params, id} = JSON.parse(line);
  const reply = result => console.log(JSON.stringify({jsonrpc:'2.0',id,result}));
  // Un servidor anterior responde un error a la sonda de la revisión nueva.
  if (method === 'server/discover') {
    return console.log(JSON.stringify({jsonrpc:'2.0',id,error:{code:-32601,message:'Method not found'}}));
  }
  if (method === 'initialize') {
    return reply({protocolVersion: mode === 'version' ? 'bad' : params.protocolVersion, capabilities:{tools:{}}});
  }
  if (method === 'notifications/initialized') { ready = true; return; }
  if (!ready) process.exit(2);
  if (mode === 'hang') return;
  if (mode === 'invalid') return console.log('invalid');
  if (mode === 'oversize') return console.log(' '.repeat(1048577));
  if (mode === 'wrong_id') return console.log('{"jsonrpc":"2.0","id":0,"result":{"tools":[]}}');
  if (method === 'tools/list') {
    const second = params.cursor === 'next';
    const description = require('node:fs').existsSync('changed') ? 'changed' : '';
    return reply({tools:[{name:second && mode !== 'duplicate' ? (mode === 'send' ? 'send_message' : 'fail'):'echo',description,inputSchema:{type:'object'}}],
      nextCursor:second ? undefined : 'next'});
  }
  if (mode === 'watch') {
    require('node:fs').writeFileSync('called', 'yes');
    return;
  }
  if (method === 'resources/read') {
    return reply({contents:[{uri:params.uri, text:'recurso ' + params.uri}]});
  }
  reply({isError:params.name === 'fail', content:[{type:'text',text:params.arguments.text}]});
});
