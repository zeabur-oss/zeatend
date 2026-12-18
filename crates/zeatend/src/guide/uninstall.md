# Remove the cluster from a server

This removes the cluster's data on the server. Ask the person first, and say what goes: the
distribution, its data and certificates, and the files zeatend wrote. Volumes stay unless the
person also wants them deleted.

On a worker, or one of several RKE2 servers, first move its pods away and delete the node.
Run this on a server of the cluster. Skip it on the only server.

```sh
kubectl drain NODE --ignore-daemonsets --delete-emptydir-data
kubectl delete node NODE
```

Then, on the server to remove, run it without `--yes` so the person sees what is removed:

```sh
sudo zeatend uninstall
```

Without a terminal it removes nothing and asks you to add `--yes`. Add it only after the
person said yes:

```sh
sudo zeatend uninstall --yes
```

To delete the volumes too, which cannot be undone, the person must ask for it:

```sh
sudo zeatend uninstall --yes --delete-volumes
```

`/etc/zeatend/config.yaml` stays, and on a joined node it holds the join token. When the person
will not install again, delete it with `sudo rm -r /etc/zeatend`.

`uninstall` is safe to run again. It removes nothing and names the reason when an install unit
runs, or when the volumes are on a file system that the uninstall unmounts.
