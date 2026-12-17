#!/bin/sh
name=${0##*/}
{
  printf '%s' "$name"
  for a in "$@"; do printf '\t%s' "$a"; done
  printf '\n'
  printf 'env\tAWS_PROFILE=%s\tAWS_ACCESS_KEY_ID=%s\tAWS_SECRET_ACCESS_KEY=%s\tAWS_DEFAULT_REGION=%s\tAZURE_CLIENT_SECRET=%s\tGOOGLE_APPLICATION_CREDENTIALS=%s\tKUBECONFIG=%s\n' "$AWS_PROFILE" "$AWS_ACCESS_KEY_ID" "$AWS_SECRET_ACCESS_KEY" "$AWS_DEFAULT_REGION" "$AZURE_CLIENT_SECRET" "$GOOGLE_APPLICATION_CREDENTIALS" "$KUBECONFIG"
} >> "@LOG@"
write_config() {
printf '%s\n' 'apiVersion: v1' 'kind: Config' 'clusters:' '- name: c1' '  cluster: {server: "https://c1"}' 'users:' '- name: u1' '  user:' '    exec:' '      apiVersion: client.authentication.k8s.io/v1beta1' '      command: aws' '      env:' '      - {name: KEEP, value: "1"}' '      - {name: KUBESCOPE_ACCOUNT, value: stale}' '- name: u2' '  user: {token: abc}' '- name: u3' > "$1"
}
case "$name $1 $2" in
  "aws eks list-clusters") case "$*" in *boom*) echo "An error occurred: Bearer abcdefghij12345 bad" >&2; exit 254;; esac
     case "$*" in *us-west-2*) echo '{"clusters": ["w1", "w2"]}';; *empty*) echo '{"clusters": []}';; *) echo '{"clusters": ["e1", 7]}';; esac;;
  "aws eks update-kubeconfig") shift 2; while [ $# -gt 0 ]; do [ "$1" = "--kubeconfig" ] && write_config "$2"; shift; done;;
  "az login --service-principal") case "$*" in *denied*) printf '\n  \nERROR: password=hunter2 refused\nsecond line\n' >&2; exit 1;; esac;;
  "az aks list") echo '[{"name": "k1", "location": "westus", "resourceGroup": "rg1"}, {"name": "", "location": "x"}, {"location": "y"}, "text", {"name": 5, "location": null}]';;
  "az aks get-credentials") shift 2; while [ $# -gt 0 ]; do [ "$1" = "--file" ] && write_config "$2"; shift; done;;
  "kubelogin convert-kubeconfig --login") :;;
  "gcloud auth activate-service-account") case "$*" in *badkey*) echo "not json at all" ; exit 0;; esac;;
  "gcloud container clusters") if [ "$3" = "list" ]; then case "$*" in *badjson*) echo "not json";; *) echo '[{"name": "g1", "location": "us-central1-a"}, {"name": "g2", "location": "europe-west1"}]';; esac
     else write_config "$KUBECONFIG"; fi;;
esac
exit 0
