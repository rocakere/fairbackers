#!/usr/bin/env bash
# 清空本地链并从零重建，一路跑到母子双链路（含 5% 的 660 秒阶梯释放验证）。
set -u
cd /mnt/d/fair/program
export CONFIRM=1
run() {
  echo ""
  echo "########## $* ##########"
  bash "$@" 2>&1 | grep -v -i deprecat
  local rc=${PIPESTATUS[0]}
  echo "########## exit=$rc ($*) ##########"
  return $rc
}
run _local-validator.sh reset || exit 1
run _deploy-local.sh || exit 1
run _local-1-configs.sh || exit 1
run _local-2-bootstrap.sh || exit 1
run _fund-pa.sh || exit 1
run _local-3-e2e.sh || exit 1
run _local-4-child.sh || exit 1
echo ""
echo "ALL DONE"
