<?php
// BHServe: MongoDB databases and their users, through PHP's own MongoDB extension (no mongosh needed).
//   php -d extension=mongodb mongo-admin.php {ping|list|create|passwd|drop|stop|series} [name]
// The password comes from BHSERVE_DB_PASSWORD only, never from the command line. Port: BHSERVE_MONGO_PORT (tests).
use MongoDB\Driver\Command;
use MongoDB\Driver\Manager;

error_reporting(E_ALL & ~E_DEPRECATED);
ini_set('display_errors', 'stderr');

function stop(string $msg): void
{
    fwrite(STDERR, $msg . "\n");
    exit(1);
}

if (PHP_SAPI !== 'cli') {
    exit(1);
}
if (!class_exists(Manager::class)) {
    stop("PHP's MongoDB extension is missing");
}
$cmd = $argv[1] ?? '';
$name = $argv[2] ?? '';
$pw = (string) getenv('BHSERVE_DB_PASSWORD');
if (in_array($cmd, ['create', 'passwd', 'drop'], true)
    && (!preg_match('~^[A-Za-z0-9_]{1,63}$~D', $name) || in_array(strtolower($name), ['admin', 'config', 'local'], true))) {
    stop("invalid database name '$name'");
}

try {
    $port = (int) (getenv('BHSERVE_MONGO_PORT') ?: 27017);
    $m = new Manager("mongodb://127.0.0.1:$port/?directConnection=true", ['serverSelectionTimeoutMS' => 2000, 'connectTimeoutMS' => 2000]);
    $run = fn (string $db, array $c): array => $m->executeCommand($db, new Command($c))->toArray();
    // A user belongs to the database of the same name (authSource = that database).
    $setUser = function () use ($run, $name, $pw): void {
        $has = $run($name, ['usersInfo' => $name])[0]->users;
        $run($name, [$has ? 'updateUser' : 'createUser' => $name, 'pwd' => $pw, 'roles' => [['role' => 'dbOwner', 'db' => $name]]]);
    };
    switch ($cmd) {
        case 'ping':
            $run('admin', ['ping' => 1]);
            break;
        case 'list': // name <tab> 1 if it has a user of its own
            $users = [];
            foreach ($run('admin', ['usersInfo' => ['forAllDBs' => true]])[0]->users as $u) {
                $users[$u->db . '/' . $u->user] = true;
            }
            foreach ($run('admin', ['listDatabases' => 1, 'nameOnly' => true])[0]->databases as $d) {
                if (!in_array($d->name, ['admin', 'config', 'local'], true)) {
                    echo $d->name, "\t", isset($users["$d->name/$d->name"]) ? 1 : 0, "\n";
                }
            }
            break;
        case 'create':
            // A MongoDB database exists only once something is in it.
            if (!$run($name, ['listCollections' => 1, 'nameOnly' => true])) {
                $run($name, ['create' => 'bhserve']);
            }
            if ($pw !== '') {
                $setUser();
            }
            break;
        case 'passwd':
            if ($pw === '') {
                stop('no password given');
            }
            $setUser();
            break;
        case 'drop':
            $run($name, ['dropAllUsersFromDatabase' => 1]);
            $run($name, ['dropDatabase' => 1]);
            break;
        case 'stop': // Windows: the server is an ordinary program there and must be asked to close its files
            try {
                $run('admin', ['shutdown' => 1]);
            } catch (MongoDB\Driver\Exception\ConnectionException $e) { // it hangs up: that is the answer
            }
            break;
        case 'series': // after an upgrade: let the data use this version, or the next upgrade would refuse it
            $v = implode('.', array_slice(explode('.', $run('admin', ['buildInfo' => 1])[0]->version), 0, 2));
            $run('admin', ['setFeatureCompatibilityVersion' => $v, 'confirm' => true]);
            break;
        default:
            stop('usage: mongo-admin.php {ping|list|create|passwd|drop|stop|series} [name]');
    }
} catch (Throwable $e) {
    stop($e->getMessage());
}
