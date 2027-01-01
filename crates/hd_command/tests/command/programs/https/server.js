// Servers that each have another certificate. Prints their ports, in the order of `all`.
const { readFileSync } = require('node:fs');
const https = require('node:https');
const pem = (name) => readFileSync(`${process.argv[2]}/${name}.pem`);
const all = [
  { cert: pem('chain'), key: pem('ec-key') },
  { cert: pem('rsa'), key: pem('rsa-key') },
  { cert: pem('expired'), key: pem('ec-key') },
  { cert: pem('chain'), key: pem('ec-key'), ca: pem('client-root'), requestCert: true },
  { cert: pem('chain'), key: pem('ec-key'), maxVersion: 'TLSv1.2' },
];
const ports = all.map(
  (options) =>
    new Promise((resolve) => {
      const server = https.createServer(options, (request, response) => {
        const chunks = [];
        request.on('data', (chunk) => chunks.push(chunk));
        request.on('end', () => {
          const body = Buffer.concat(chunks);
          response.end(request.url === '/echo' ? body : Buffer.alloc(3e6, 'h'));
        });
      });
      server.on('tlsClientError', () => {});
      server.listen(0, '127.0.0.1', () => resolve(server.address().port));
    }),
);
Promise.all(ports).then((list) => console.log(list.join(' ')));
